//! Протокол: то, чего нет в записи оригинала, — кодировка, длина строк, конец ввода.

mod common;
#[path = "../src/greeting.rs"]
mod greeting;

use ci_json::Json;
use common::web::{HELLO, Home, wait};
use common::{Session, folder, serve};
use std::io::Read;

const PING: &str = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
const PONG: &str = r#"{"jsonrpc":"2.0","id":1,"result":{}}"#;
const LIMIT: usize = 16 * 1024 * 1024;

/// Сеанс, в котором клиент уже представился: иначе конец ввода — ошибка.
fn talk(name: &str) -> Session {
    let mut session = serve(&[folder(name)]);
    session.open();
    session
}

fn error_code(answer: &str) -> Option<i64> {
    let answer = Json::parse(answer).unwrap();
    assert!(answer.get("id").is_none());
    answer.get("error")?.get("code")?.as_i64()
}

#[test]
fn text_that_is_not_utf8_gets_a_parse_error() {
    let mut session = talk("utf8");
    for line in [
        &b"\xff\xfe"[..],
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"p\xffng\"}",
        b"\xc3",
    ] {
        session.send(line);
        assert_eq!(
            error_code(session.receive().unwrap().as_str()),
            Some(-32700)
        );
    }
    assert_eq!(session.ask(PING), PONG);
    assert_eq!(session.close(), Some(0));
}

#[test]
fn a_line_over_the_limit_is_skipped_and_reported() {
    let mut session = talk("long");
    let chunk = vec![b'a'; 1024 * 1024];
    for _ in 0..40 {
        session.send_part(&chunk);
    }
    session.send(b"");
    assert_eq!(
        error_code(session.receive().unwrap().as_str()),
        Some(-32700)
    );
    assert_eq!(session.ask(PING), PONG);
    assert_eq!(session.close(), Some(0));
}

#[test]
fn a_line_of_the_limit_is_still_read() {
    let mut session = talk("limit");
    let mut line = PING.to_string();
    while line.len() < LIMIT {
        line.push(' ');
    }
    assert_eq!(session.ask(line.as_str()), PONG);
    line.push(' ');
    assert_eq!(
        error_code(session.ask(line.as_str()).as_str()),
        Some(-32700)
    );
    assert_eq!(session.close(), Some(0));
}

#[test]
fn deep_nesting_is_an_error_and_not_a_crash() {
    let mut session = talk("deep");
    let line = "[".repeat(1_000_000);
    assert_eq!(
        error_code(session.ask(line.as_str()).as_str()),
        Some(-32700)
    );
    assert_eq!(session.ask(PING), PONG);
    assert_eq!(session.close(), Some(0));
}

#[test]
fn messages_may_come_in_pieces_and_without_the_last_newline() {
    let mut session = talk("pieces");
    let (head, tail) = PING.split_at(20);
    session.send_part(head.as_bytes());
    std::thread::sleep(std::time::Duration::from_millis(50));
    session.send_part(tail.as_bytes());
    session.send_part(b"\r\n\r\n  \n");
    assert_eq!(session.receive().as_deref(), Some(PONG));
    session.send_part(PING.as_bytes());
    session.end_input();
    assert_eq!(session.receive().as_deref(), Some(PONG));
    assert_eq!(session.close(), Some(0));
}

#[test]
fn many_messages_at_once_keep_their_order() {
    let mut session = talk("batch");
    let mut lines = String::new();
    for id in 0..500 {
        lines.push_str(
            format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"ping\"}}\n").as_str(),
        );
    }
    session.send_part(lines.as_bytes());
    for id in 0..500 {
        let expected = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{}}}}");
        assert_eq!(session.receive(), Some(expected));
    }
    assert_eq!(session.close(), Some(0));
}

/// Вызовы, которым не хватило места, ждут в очереди, а чтение идёт дальше: `ping` не ждёт их.
/// Вызов git задерживает канал на месте объекта, который назван в `.git/HEAD`.
#[test]
fn calls_that_wait_for_their_turn_do_not_delay_the_ping() {
    const FIRST: usize = 40;
    const CALLS: usize = 400;
    let calls = |ids: std::ops::Range<usize>| {
        let mut lines = String::new();
        for id in ids {
            lines.push_str(
                format!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"tools/call\",\"params\":{{\"name\":\"git_log\",\"arguments\":{{\"repo\":\"r\"}}}}}}\n"
                )
                .as_str(),
            );
        }
        lines
    };
    let home = Home::new("protocol-queue");
    let root = home.repo("r", &[("a.py", "def a():\n    pass\n")]);
    let commit = "a".repeat(40);
    let pipe = format!("{root}/.git/objects/aa/{}", &commit[2..]);
    std::fs::create_dir_all(format!("{root}/.git/objects/aa")).unwrap();
    std::fs::create_dir_all(format!("{root}/.git/refs")).unwrap();
    std::fs::write(format!("{root}/.git/HEAD"), format!("{commit}\n")).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    home.configure("[mcp]\ntool_timeout_sec = 5", &["r"]);
    let config = format!("{}/daemon.toml", home.dir);
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str("git = true\n");
    std::fs::write(&config, text).unwrap();
    let mut session = Session::start(home.command(&["serve", "--config", config.as_str()]));
    assert!(session.ask(HELLO).contains("serverInfo"));

    let mut lines = calls(100..100 + FIRST);
    lines.push_str("{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{\"requestId\":100}}\n");
    session.send_part(lines.as_bytes());
    assert_eq!(session.ask(PING), PONG);
    // Очередь тоже не бесконечна: дальше ждёт и чтение, но не теряется ничего. Конец ввода не
    // отменяет тех, кто ждёт: ответ получает каждый и один раз.
    session.send_part(calls(100 + FIRST..100 + CALLS).as_bytes());
    session.end_input();
    let mut answered = Vec::new();
    for _ in 0..CALLS {
        let answer = Json::parse(&session.receive().unwrap()).unwrap();
        answered.push(answer.get("id").unwrap().as_i64().unwrap());
    }
    answered.sort();
    let expected: Vec<i64> = (100..100 + CALLS as i64).collect();
    assert_eq!(answered, expected);
    assert_eq!(session.close(), Some(0));
}

/// О новом списке инструментов клиент узнаёт и без HTTP.
#[test]
fn a_new_list_of_tools_is_announced() {
    let home = Home::new("protocol-notice");
    home.repo("r", &[("a.py", "def a():\n    pass\n")]);
    home.configure("", &["r"]);
    let config = format!("{}/daemon.toml", home.dir);
    let mut session = Session::start(home.command(&["serve", "--config", config.as_str()]));
    assert!(session.ask(HELLO).contains("serverInfo"));
    // Настройки смотрит отдельный поток: пусть сначала прочтёт прежние.
    std::thread::sleep(std::time::Duration::from_millis(1200));
    home.configure("", &["r=bsl"]);
    let notice = wait("извещение", || {
        Some(session.ask(PING)).filter(|line| line != PONG)
    });
    assert_eq!(
        notice,
        r#"{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}"#
    );
    assert_eq!(session.receive().as_deref(), Some(PONG));
    session.end_input();
}

#[test]
fn a_client_that_stopped_reading_ends_the_server_quietly() {
    let mut session = talk("gone");
    assert_eq!(session.ask(PING), PONG);
    assert_eq!(session.stop_reading(PING), Some(0));
}

#[test]
fn a_journal_that_cannot_be_written_does_not_stop_the_server() {
    let dir = folder("journal");
    let mut command = common::program();
    command.args(["serve", "--path", &dir]);
    command.stderr(
        std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap(),
    );
    let mut session = Session::start(command);
    session.open();
    assert_eq!(session.ask(PING), PONG);
    assert_eq!(session.close(), Some(0));
}

#[test]
fn input_that_ends_before_the_client_said_hello_is_an_error() {
    for (name, line) in [
        ("empty", ""),
        ("ping", PING),
        (
            "foreign",
            r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#,
        ),
        (
            "wrong-hello",
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1","title":5}}}"#,
        ),
    ] {
        let mut command = common::program();
        command.args(["serve", "--path", &folder(&format!("hello-{name}"))]);
        command.stderr(std::process::Stdio::piped());
        let mut session = Session::start(command);
        if !line.is_empty() {
            session.ask(line);
        }
        session.end_input();
        assert_eq!(session.receive(), None);
        let mut log = String::new();
        let mut stderr = session.child.stderr.take().unwrap();
        stderr.read_to_string(&mut log).unwrap();
        assert!(
            log.contains("connection closed: initialize request"),
            "{name}: {log}"
        );
        assert_eq!(session.close(), Some(1), "{name}");
    }
}

/// Каждый случай проверен на оригинале.
#[test]
fn types_in_the_greeting_are_checked() {
    for (text, is_right) in [
        (r#"{"name":"t","version":"1"}"#, true),
        (r#"{"name":"t","version":"1","title":null,"foo":5}"#, true),
        (r#"{"name":"t","version":"1","title":5}"#, false),
        (r#"{"name":"t","version":"1","websiteUrl":{}}"#, false),
        (r#"{"name":"t"}"#, false),
        (r#"{"name":"t","version":"1","icons":[]}"#, true),
        (r#"{"name":"t","version":"1","icons":[{}]}"#, false),
        (
            r#"{"name":"t","version":"1","icons":[{"src":"a","sizes":["any"],"theme":"dark"}]}"#,
            true,
        ),
        (
            r#"{"name":"t","version":"1","icons":[{"src":"a","theme":"blue"}]}"#,
            false,
        ),
    ] {
        let value = Json::parse(text).unwrap();
        assert_eq!(greeting::is_client(&value), is_right, "{text}");
    }
    for (text, is_right) in [
        ("{}", true),
        ("[]", false),
        (r#"{"tasks":5,"foo":5,"roots":null}"#, true),
        (r#"{"roots":{"listChanged":true}}"#, true),
        (r#"{"roots":{"listChanged":1}}"#, false),
        (r#"{"experimental":{"a":{}}}"#, true),
        (r#"{"experimental":{"a":1}}"#, false),
        (r#"{"extensions":{"a":null}}"#, false),
        (r#"{"sampling":{"tools":{}}}"#, true),
        (r#"{"sampling":{"context":[]}}"#, false),
        (
            r#"{"elicitation":{"form":{"schemaValidation":true},"url":{}}}"#,
            true,
        ),
        (
            r#"{"elicitation":{"form":{"schemaValidation":"x"}}}"#,
            false,
        ),
    ] {
        let value = Json::parse(text).unwrap();
        assert_eq!(greeting::is_capabilities(&value), is_right, "{text}");
    }
}
