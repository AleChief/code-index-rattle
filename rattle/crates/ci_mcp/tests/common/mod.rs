//! Общее для тестов: запуск `ci_mcp` и временные папки.
#![allow(dead_code)]

pub mod web;

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};
use std::time::Duration;

pub const PROGRAM: &str = env!("CARGO_BIN_EXE_ci_mcp");

const HELLO: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;
const CALL: &str = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"stat_file","arguments":{"path":"a.py"}}}"#;

/// Новая папка с одним файлом. Имя должно быть своим у каждого теста.
pub fn folder(name: &str) -> String {
    let path = format!("{}/ci_mcp-{name}", env!("CARGO_TARGET_TMPDIR"));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    std::fs::write(format!("{path}/a.py"), "def helper():\n    pass\n").unwrap();
    path
}

/// Программа со своей домашней папкой, в которой демона нет.
pub fn program() -> Command {
    let mut command = Command::new(PROGRAM);
    let home = format!("{}/ci_mcp-no-daemon", env!("CARGO_TARGET_TMPDIR"));
    command.env("CODE_INDEX_HOME", home);
    command
}

pub fn run(arguments: &[&str]) -> Output {
    program()
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

pub fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap()
}

/// Сеанс с работающим сервером.
pub struct Session {
    pub child: Child,
    input: Option<ChildStdin>,
    output: Option<BufReader<ChildStdout>>,
}

pub fn serve(places: &[String]) -> Session {
    let mut command = program();
    command.arg("serve");
    for place in places {
        command.arg("--path").arg(place);
    }
    command.stderr(Stdio::null());
    Session::start(command)
}

impl Session {
    pub fn start(mut command: Command) -> Session {
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let input = child.stdin.take();
        let output = child.stdout.take().map(BufReader::new);
        Session {
            child,
            input,
            output,
        }
    }

    /// Без перевода строки.
    pub fn send_part(&mut self, bytes: &[u8]) {
        let input = self.input.as_mut().unwrap();
        input.write_all(bytes).unwrap();
        input.flush().unwrap();
    }

    pub fn send(&mut self, line: &[u8]) {
        self.send_part(line);
        self.send_part(b"\n");
    }

    pub fn receive(&mut self) -> Option<String> {
        let mut line = String::new();
        match self.output.as_mut().unwrap().read_line(&mut line).unwrap() {
            0 => None,
            _ => Some(line.trim_end_matches('\n').to_string()),
        }
    }

    pub fn ask(&mut self, line: &str) -> String {
        self.send(line.as_bytes());
        self.receive().unwrap()
    }

    /// Открывает сеанс и ждёт, пока сервер откроет папку.
    pub fn open(&mut self) {
        self.ask(HELLO);
        let answer = self.ask(CALL);
        assert!(answer.contains(r#""isError":false"#), "{answer}");
    }

    pub fn end_input(&mut self) {
        self.input = None;
    }

    /// Закрывает свой конец stdout и шлёт строку, пока сервер не выйдет. Возвращает
    /// код выхода. Одной строки мало: пока соседний тест порождает процесс, у того
    /// на миг остаётся копия этого конца, и ответ уходит без ошибки.
    pub fn stop_reading(mut self, line: &str) -> Option<i32> {
        self.output = None;
        for _ in 0..500 {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code();
            }
            // Сервер мог выйти между проверкой и записью.
            let _ = writeln!(self.input.as_mut().unwrap(), "{line}");
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("сервер не заметил, что его не читают");
    }

    /// Закрывает stdin; больше ответов быть не должно. Возвращает код выхода.
    pub fn close(mut self) -> Option<i32> {
        self.end_input();
        assert_eq!(self.receive(), None);
        self.child.wait().unwrap().code()
    }
}

/// Сообщение о пропуске идёт в обход `println!`: вывод прошедших тестов cargo не показывает.
pub fn skipped(test: &str, reason: &str) {
    let line = format!("ПРОПУЩЕНО: {test}: {reason}\n");
    let _ = std::io::Write::write_all(&mut std::io::stderr(), line.as_bytes());
}
