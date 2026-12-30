//! Домашняя папка с демоном и сервером HTTP и клиент к ним.
#![allow(dead_code)]

use super::PROGRAM;
use ci_json::Json;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

pub const HELLO: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;
const PATIENCE: Duration = Duration::from_secs(20);

/// Порт для сервера, который ещё не запущен. Порты, которые раздаёт система, не годятся: до
/// запуска такой достанется другому тесту или исходящему соединению. Занимать порт для
/// проверки нельзя: копия сокета живёт в процессе, который другой тест как раз порождает,
/// и первые соединения с сервером уходят в неё.
pub fn free_port() -> u16 {
    static TAKEN: AtomicU32 = AtomicU32::new(0);
    loop {
        let step = TAKEN.fetch_add(1, Ordering::Relaxed);
        let port = 10_000 + (std::process::id().wrapping_mul(131).wrapping_add(step)) % 20_000;
        let port = u16::try_from(port).unwrap();
        if TcpStream::connect(("127.0.0.1", port)).is_err() {
            return port;
        }
    }
}

/// Ждёт, пока `check` не вернёт `Some`.
pub fn wait<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(started.elapsed() < PATIENCE, "не дождались: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub struct Reply {
    pub status: u16,
    head: String,
    pub body: String,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        for line in self.head.lines().skip(1) {
            let (key, value) = line.split_once(':').unwrap();
            if key.eq_ignore_ascii_case(name) {
                return Some(value.trim());
            }
        }
        None
    }

    /// Последнее событие потока или само тело.
    pub fn message(&self) -> Json {
        let mut last = self.body.as_str();
        for line in self.body.lines() {
            if let Some(data) = line.strip_prefix("data: ") {
                last = data;
            }
        }
        Json::parse(last).unwrap_or_else(|_| panic!("не JSON: {}", self.body))
    }
}

fn unchunk(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(at) = data.windows(2).position(|pair| pair == b"\r\n") {
        let size = std::str::from_utf8(&data[..at]).unwrap();
        let size = usize::from_str_radix(size, 16).unwrap();
        if size == 0 {
            break;
        }
        out.extend_from_slice(&data[at + 2..at + 2 + size]);
        data = &data[at + 4 + size..];
    }
    out
}

fn write_request(port: u16, start: &str, headers: &[(&str, &str)], body: &str) -> TcpStream {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(PATIENCE)).unwrap();
    let mut text = format!("{start} HTTP/1.1\r\nConnection: close\r\n");
    if !headers.iter().any(|(name, _)| *name == "Host") {
        text.push_str(format!("Host: 127.0.0.1:{port}\r\n").as_str());
    }
    for (name, value) in headers {
        text.push_str(format!("{name}: {value}\r\n").as_str());
    }
    text.push_str(format!("Content-Length: {}\r\n\r\n{body}", body.len()).as_str());
    stream.write_all(text.as_bytes()).unwrap();
    stream
}

/// Один запрос по своему соединению. `start` — метод и путь.
pub fn send(port: u16, start: &str, headers: &[(&str, &str)], body: &str) -> Reply {
    let mut answer = Vec::new();
    write_request(port, start, headers, body)
        .read_to_end(&mut answer)
        .unwrap();
    let at = answer
        .windows(4)
        .position(|part| part == b"\r\n\r\n")
        .unwrap();
    let head = String::from_utf8(answer[..at].to_vec()).unwrap();
    let mut body = answer[at + 4..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        body = unchunk(&body);
    }
    Reply {
        status: head.split(' ').nth(1).unwrap().parse().unwrap(),
        head,
        body: String::from_utf8(body).unwrap(),
    }
}

/// Поток уведомлений сессии.
pub struct Listener(BufReader<TcpStream>);

impl Listener {
    /// Ждёт строку с `word`; `None` — поток закрыт.
    pub fn wait(&mut self, word: &str) -> Option<String> {
        let started = Instant::now();
        loop {
            // Поток не молчит: сервер шлёт в него пустые события.
            assert!(started.elapsed() < PATIENCE, "не дождались: {word}");
            let mut line = String::new();
            if self.0.read_line(&mut line).unwrap() == 0 {
                return None;
            }
            if line.contains(word) {
                return Some(line);
            }
        }
    }
}

/// Сессия клиента MCP.
#[derive(Clone)]
pub struct Client {
    pub port: u16,
    pub session: String,
}

impl Client {
    pub fn connect(port: u16) -> Client {
        let mut client = Client {
            port,
            session: String::new(),
        };
        let reply = client.post(HELLO);
        assert_eq!(reply.status, 200, "{}", reply.body);
        client.session = reply.header("mcp-session-id").unwrap().to_string();
        let note = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert_eq!(client.post(note).status, 202);
        client
    }

    pub fn post(&self, body: &str) -> Reply {
        let mut headers = vec![
            ("Content-Type", "application/json"),
            ("Accept", "application/json, text/event-stream"),
        ];
        if !self.session.is_empty() {
            headers.push(("Mcp-Session-Id", self.session.as_str()));
        }
        send(self.port, "POST /mcp", &headers, body)
    }

    /// Ответ инструмента: его JSON или, если там не JSON, текст.
    pub fn call(&self, name: &str, arguments: &str) -> Json {
        let body = format!(
            r#"{{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{{"name":"{name}","arguments":{arguments}}}}}"#
        );
        let message = self.post(&body).message();
        match message.get("result") {
            Some(result) => {
                let content = result.get("content").unwrap().as_array().unwrap();
                let text = content[0].get("text").unwrap().as_str().unwrap();
                Json::parse(text).unwrap_or_else(|_| Json::text(text))
            }
            None => message.get("error").unwrap().clone(),
        }
    }

    pub fn listen(&self) -> Listener {
        let headers = [
            ("Accept", "text/event-stream"),
            ("Mcp-Session-Id", self.session.as_str()),
        ];
        let stream = write_request(self.port, "GET /mcp", &headers, "");
        let mut listener = Listener(BufReader::new(stream));
        let start = listener.wait("HTTP/1.1").unwrap();
        assert!(start.contains(" 200 "), "{start}");
        listener
    }
}

/// Подставной сервер: на каждый запрос отвечает следующим ответом, последний повторяет.
pub struct Fake {
    pub port: u16,
    pub requests: Receiver<Request>,
}

pub struct Request {
    pub head: String,
    pub body: Json,
}

pub fn fake(address: &str, answers: &'static [(u16, &'static str)]) -> Fake {
    let listener = TcpListener::bind((address, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (sender, requests) = channel();
    std::thread::spawn(move || {
        for (at, stream) in listener.incoming().enumerate() {
            let mut reader = BufReader::new(stream.unwrap());
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert_ne!(reader.read_line(&mut head).unwrap(), 0);
            }
            let size = head.lines().find_map(|line| {
                line.to_lowercase()
                    .strip_prefix("content-length: ")?
                    .parse()
                    .ok()
            });
            let mut body = vec![0; size.unwrap()];
            reader.read_exact(&mut body).unwrap();
            let body = Json::parse(std::str::from_utf8(&body).unwrap()).unwrap();
            let (status, answer) = answers[at.min(answers.len() - 1)];
            let reply = format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
            // Сначала учёт, потом ответ: получив его, программа завершается, и тест считает запросы.
            if sender.send(Request { head, body }).is_err() {
                return;
            }
            reader.get_mut().write_all(reply.as_bytes()).unwrap();
        }
    });
    Fake { port, requests }
}

impl Fake {
    /// Сколько запросов пришло с прошлого раза.
    pub fn count(&self) -> usize {
        self.requests.try_iter().count()
    }
}

/// `CODE_INDEX_HOME` с настройками и запущенными из неё программами.
pub struct Home {
    pub dir: String,
    children: Vec<Child>,
}

impl Drop for Home {
    fn drop(&mut self) {
        for child in &mut self.children {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Home {
    /// Имя должно быть своим у каждого теста.
    pub fn new(name: &str) -> Home {
        let dir = format!("{}/ci_mcp-home-{name}", env!("CARGO_TARGET_TMPDIR"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Home {
            dir,
            children: Vec::new(),
        }
    }

    /// Папка рядом с настройками и файлы в ней.
    pub fn repo(&self, name: &str, files: &[(&str, &str)]) -> String {
        let root = format!("{}/{name}", self.dir);
        std::fs::create_dir_all(&root).unwrap();
        for (path, text) in files {
            let file = format!("{root}/{path}");
            let (folder, _) = file.rsplit_once('/').unwrap();
            std::fs::create_dir_all(folder).unwrap();
            let is_new = !std::path::Path::new(&file).exists();
            std::fs::write(&file, text).unwrap();
            if is_new {
                // Свежий файл индекс читает ещё раз, и `indexed_at` меняется посреди теста.
                let time = std::time::SystemTime::now() - Duration::from_secs(60);
                let opened = std::fs::File::options().write(true).open(&file).unwrap();
                opened.set_modified(time).unwrap();
            }
        }
        root
    }

    /// Пишет `daemon.toml`: `extra` — строки до списка папок, папка — `имя` или `имя=язык`.
    pub fn configure(&self, extra: &str, aliases: &[&str]) {
        let mut text = format!("{extra}\n");
        for alias in aliases {
            let (alias, language) = alias.split_once('=').unwrap_or((alias, ""));
            let path = format!("{}/{alias}", self.dir);
            text.push_str(format!("[[paths]]\npath = \"{path}\"\nalias = \"{alias}\"\n").as_str());
            if !language.is_empty() {
                text.push_str(format!("language = \"{language}\"\n").as_str());
            }
        }
        // Правку должно быть видно и тому, кто смотрит на время файла.
        std::fs::write(format!("{}/daemon.toml.new", self.dir), text).unwrap();
        std::fs::rename(
            format!("{}/daemon.toml.new", self.dir),
            format!("{}/daemon.toml", self.dir),
        )
        .unwrap();
    }

    pub fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(PROGRAM);
        command.args(arguments).env("CODE_INDEX_HOME", &self.dir);
        command
    }

    pub fn run(&self, arguments: &[&str]) -> Output {
        self.command(arguments)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    /// Запускает программу в фоне и возвращает её номер в `Home::kill`.
    pub fn start(&mut self, arguments: &[&str]) -> usize {
        let log = File::create(format!("{}/out-{}.txt", self.dir, self.children.len())).unwrap();
        let child = self
            .command(arguments)
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        self.children.push(child);
        self.children.len() - 1
    }

    /// То же, что `kill -9`.
    pub fn kill(&mut self, number: usize) {
        self.children[number].kill().unwrap();
        self.children[number].wait().unwrap();
    }

    pub fn has_exited(&mut self, number: usize) -> Option<i32> {
        let status = self.children[number].try_wait().unwrap()?;
        Some(status.code().unwrap_or(-1))
    }

    pub fn log(&self, number: usize) -> String {
        std::fs::read_to_string(format!("{}/out-{number}.txt", self.dir)).unwrap()
    }

    /// Состояния папок по словам демона.
    pub fn statuses(&self) -> Option<Vec<(String, String)>> {
        let output = self.run(&["daemon", "status", "--json"]);
        let answer = Json::parse(std::str::from_utf8(&output.stdout).unwrap()).ok()?;
        let mut out = Vec::new();
        for path in answer.get("paths")?.as_array()? {
            let name = path.get("path")?.as_str()?.rsplit('/').next()?.to_string();
            out.push((name, path.get("status")?.as_str()?.to_string()));
        }
        out.sort();
        Some(out)
    }

    /// Запускает демон и ждёт, пока папки не будут готовы.
    pub fn start_daemon(&mut self) -> usize {
        let number = self.start(&["daemon", "run"]);
        self.wait_ready();
        number
    }

    pub fn wait_ready(&self) {
        wait("папки готовы", || {
            let statuses = self.statuses()?;
            let is_ready = statuses.iter().all(|(_, status)| status == "ready");
            if is_ready { Some(()) } else { None }
        });
    }

    /// Запускает `serve` по HTTP и возвращает его порт.
    pub fn start_serve(&mut self, more: &[&str]) -> u16 {
        let port = free_port();
        let (number, config) = (port.to_string(), format!("{}/daemon.toml", self.dir));
        let mut arguments = vec!["serve", "--transport", "http", "--port", number.as_str()];
        if !more.contains(&"--path") && !more.contains(&"--serve-config") {
            arguments.push("--config");
            arguments.push(config.as_str());
        }
        arguments.extend_from_slice(more);
        self.start(&arguments);
        wait("serve слушает", || {
            TcpStream::connect(("127.0.0.1", port)).ok()
        });
        port
    }
}
