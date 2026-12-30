//! Клиент демона и сообщения кэшам: `client.rs` и `cache_client.rs` оригинала.

use ci_daemon::client::{DaemonClient, Trouble};
use ci_daemon::ipc::PathStatus;
use ci_daemon::targets::Targets;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

#[test]
fn an_interrupted_status_request_is_repeated_and_errors_are_told_apart() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/path-status", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for status in ["", "200 OK", "503 Service Unavailable"] {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = [0; 1024];
            assert!(socket.read(&mut request).unwrap() > 0);
            if !status.is_empty() {
                let body = r#"{"status":"ready","path":"repo"}"#;
                write!(
                    socket,
                    "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
            }
        }
    });
    let client = DaemonClient::new();
    assert_eq!(client.ask_status(&url).unwrap().status, PathStatus::Ready);
    match client.ask_status(&url) {
        Err(Trouble::Failed(message)) => assert_eq!(
            message,
            "Не удалось получить статус пути от демона (HTTP 503 Service Unavailable). Повторите запрос."
        ),
        other => panic!("{other:?}"),
    }
    server.join().unwrap();
    match client.ask_status(&url) {
        Err(Trouble::Offline(message)) => {
            assert!(message.starts_with("Демон code-index недоступен ("));
            assert!(message.ends_with("). Проверьте запуск демона и CODE_INDEX_HOME."));
        }
        other => panic!("{other:?}"),
    }
}

/// Принимает `count` запросов и возвращает их первые строки и тела.
fn receive(listener: TcpListener, count: usize) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for _ in 0..count {
        let (mut socket, _) = listener.accept().unwrap();
        let mut text = String::new();
        let mut bytes = [0; 4096];
        while !text.contains("\r\n\r\n") || !text.ends_with('}') {
            let size = socket.read(&mut bytes).unwrap();
            assert!(size > 0, "{text}");
            text.push_str(std::str::from_utf8(&bytes[..size]).unwrap());
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}")
            .unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        out.push((head.lines().next().unwrap().to_string(), body.to_string()));
    }
    out
}

#[test]
fn caches_hear_about_changed_files() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let targets = Targets::new(&["   ".to_string(), String::new(), url.clone()]);
    assert_eq!(targets.urls(), [url.trim_end_matches('/')]);
    let server = std::thread::spawn(move || receive(listener, 3));
    let files = [("src/X.bsl".to_string(), 17)];
    targets.mark_dirty("ut", &[]);
    targets.invalidate("ut", &[], false);
    targets.mark_dirty("ut", &files);
    targets.invalidate("ut", &files, false);
    // Сменились настройки, а файлы нет.
    targets.invalidate("ut", &[], true);
    let requests = server.join().unwrap();
    assert_eq!(
        requests,
        [
            (
                "POST /mark-dirty HTTP/1.1".to_string(),
                r#"{"files":[{"mtime":17,"path":"src/X.bsl"}],"repo":"ut"}"#.to_string()
            ),
            (
                "POST /invalidate HTTP/1.1".to_string(),
                r#"{"file_paths":["src/X.bsl"],"repo":"ut"}"#.to_string()
            ),
            (
                "POST /invalidate HTTP/1.1".to_string(),
                r#"{"repo":"ut"}"#.to_string()
            ),
        ]
    );
}

#[test]
fn an_unreachable_cache_does_no_harm() {
    let files = [("src/X.bsl".to_string(), 17)];
    Targets::new(&["http://127.0.0.1:1".to_string()]).invalidate("ut", &files, false);
    Targets::new(&[]).invalidate("ut", &files, false);
}

/// Молчащий адрес не задерживает остальные, а два таких ждут один срок, а не два.
#[test]
fn silent_caches_are_waited_for_together() {
    let silent = [
        TcpListener::bind("127.0.0.1:0").unwrap(),
        TcpListener::bind("127.0.0.1:0").unwrap(),
    ];
    let live = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut urls = Vec::new();
    for listener in [&silent[0], &silent[1], &live] {
        urls.push(format!("http://{}", listener.local_addr().unwrap()));
    }
    let targets = Targets::new(&urls);
    let started = Instant::now();
    let server = std::thread::spawn(move || {
        let mut requests = receive(live, 2);
        requests.sort();
        (requests, started.elapsed())
    });
    targets.invalidate("ut", &[("src/X.bsl".to_string(), 17)], true);
    assert!(started.elapsed() < Duration::from_millis(3500));
    let (requests, heard) = server.join().unwrap();
    assert!(heard < Duration::from_millis(1500));
    // Вторая просьба — для ответов без списка файлов.
    let line = "POST /invalidate HTTP/1.1".to_string();
    assert_eq!(
        requests,
        [
            (
                line.clone(),
                r#"{"file_paths":["src/X.bsl"],"repo":"ut"}"#.to_string()
            ),
            (line, r#"{"repo":"ut"}"#.to_string()),
        ]
    );
}
