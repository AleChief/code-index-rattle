//! Клиент на своём сервере и на поддельных серверах с заранее записанным ответом.

mod common;

use ci_http::{Call, Client, ClientConfig, Config, HttpError};
use common::start;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::atomic::Ordering;
use std::thread;
use std::time::{Duration, Instant};

/// Сервер, который на каждое соединение отвечает очередной записью и закрывает его.
fn fake(answers: Vec<String>) -> (SocketAddr, thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let thread = thread::spawn(move || {
        let mut requests = Vec::new();
        for answer in answers {
            let (mut stream, _) = listener.accept().unwrap();
            let mut piece = [0u8; 65536];
            let count = stream.read(&mut piece).unwrap();
            requests.push(String::from_utf8_lossy(&piece[..count]).to_string());
            let _ = stream.write_all(answer.as_bytes());
        }
        requests
    });
    (address, thread)
}

fn fetch(answer: &str) -> Result<(u16, String), HttpError> {
    let (address, thread) = fake(vec![answer.to_string()]);
    let client = Client::new(ClientConfig::new());
    let result = client.send(&Call::get(format!("http://{address}/x").as_str()));
    thread.join().unwrap();
    match result {
        Ok(answer) => Ok((answer.status, answer.text())),
        Err(error) => Err(error),
    }
}

#[test]
fn talks_to_the_server() {
    let server = start(Config::new());
    let client = Client::new(ClientConfig::new());
    let answer = client
        .send(&Call::get(server.url("/health").as_str()))
        .unwrap();
    assert_eq!(
        (answer.status, answer.text().as_str()),
        (200, "{\"ok\":true}")
    );
    assert_eq!(answer.headers.get("Content-Type"), Some("application/json"));
    let answer = client
        .send(&Call::get(server.url("/none").as_str()))
        .unwrap();
    assert!(!answer.is_success());
    assert_eq!(answer.status_text(), "404 Not Found");
    let body = "привет ".repeat(5000);
    let answer = client
        .send(&Call::post_json(
            server.url("/echo").as_str(),
            body.as_str(),
        ))
        .unwrap();
    assert_eq!(answer.text(), body);
    let answer = client
        .send(&Call::post_json(server.url("/echo").as_str(), ""))
        .unwrap();
    assert_eq!((answer.status, answer.body.len()), (200, 0));
    let mut call = Call::get(server.url("/describe?q=а б&c=%20#x").as_str());
    call.headers.push("X-One", "1");
    assert_eq!(
        client.send(&call).unwrap().text(),
        format!(
            "GET /describe ?q=%D0%B0%20%D0%B1&c=%20\nX-One=1\naccept=*/*\nhost={}\n",
            server.address
        ),
    );
    let mut call = Call::get(server.url("/health").as_str());
    call.method = "HEAD".to_string();
    let answer = client.send(&call).unwrap();
    assert_eq!((answer.status, answer.body.len()), (200, 0));
    let answer = client
        .send(&Call::get(server.url("/events").as_str()))
        .unwrap();
    assert_eq!(answer.text(), ":\n\ndata: {\"n\":1}\n\n");
    // Сервер отказал, не дочитав тела: ответ всё равно виден.
    let answer = client.send(&Call::post(
        server.url("/echo").as_str(),
        "a/b",
        vec![1; 20_000_000],
    ));
    assert_eq!(answer.unwrap().status, 413);
    assert_eq!(server.stop(), 0);
}

#[test]
fn reads_a_stream_piece_by_piece() {
    let server = start(Config::new());
    let client = Client::new(ClientConfig::new());
    let mut incoming = client
        .open(&Call::get(server.url("/wait").as_str()))
        .unwrap();
    assert_eq!(incoming.status, 200);
    assert_eq!(
        incoming.read_piece(Duration::from_millis(50)),
        Err(HttpError::Timeout)
    );
    server.stopper.stop();
    assert_eq!(
        incoming.read_piece(Duration::from_secs(5)),
        Ok(b"data: bye\n\n".to_vec())
    );
    assert_eq!(incoming.read_piece(Duration::from_secs(5)), Ok(Vec::new()));
    server.stop();
}

#[test]
fn reads_every_framing() {
    let cases = [
        (
            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi there",
            200,
            "hi",
        ),
        ("HTTP/1.1 200\r\nContent-Length: 2\r\n\r\nhi", 200, "hi"),
        ("HTTP/1.1 500 \r\n\r\nuntil close", 500, "until close"),
        ("HTTP/1.0 200 OK\r\n\r\nold", 200, "old"),
        (
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhi\r\n1;x\r\n!\r\n0\r\nT: 1\r\n\r\n",
            200,
            "hi!",
        ),
        (
            "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early Hints\r\nA: b\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nx",
            200,
            "x",
        ),
        ("HTTP/1.1 204 No Content\r\n\r\njunk", 204, ""),
        (
            "HTTP/1.1 304 Not Modified\r\nContent-Length: 9\r\n\r\n",
            304,
            "",
        ),
    ];
    for (answer, status, body) in cases {
        assert_eq!(fetch(answer), Ok((status, body.to_string())), "{answer:?}");
    }
}

#[test]
fn refuses_broken_answers() {
    let closed = [
        "",
        "HTTP/1.1 200 OK\r\nContent-Le",
        "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhi",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n",
    ];
    for answer in closed {
        assert_eq!(fetch(answer), Err(HttpError::Closed), "{answer:?}");
    }
    let wrong = [
        "SSH-2.0-OpenSSH\r\n\r\n",
        "HTTP/1.1 20 OK\r\n\r\n",
        "HTTP/1.1 2000 OK\r\n\r\n",
        "HTTP/1.1 099 OK\r\n\r\n",
        "HTTP/2.0 200 OK\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\nhi",
        "HTTP/1.1 200 OK\r\nContent-Length: two\r\n\r\nhi",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\nhi\r\n0\r\n\r\n",
    ];
    for answer in wrong {
        assert!(
            matches!(fetch(answer), Err(HttpError::Protocol(_))),
            "{answer:?}"
        );
    }
    let endless = "HTTP/1.1 100 Continue\r\n\r\n".repeat(100);
    assert!(matches!(fetch(endless.as_str()), Err(HttpError::Usage(_))));
    let long = format!("HTTP/1.1 200 OK\r\nX: {}\r\n\r\n", "a".repeat(100_000));
    assert!(matches!(
        fetch(long.as_str()),
        Err(HttpError::Protocol(_)) | Err(HttpError::Closed)
    ));
}

#[test]
fn limits_the_answer() {
    for answer in [
        "HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\nhello world",
        "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nb\r\nhello world\r\n0\r\n\r\n",
        "HTTP/1.1 200 OK\r\n\r\nhello world",
    ] {
        let (address, thread) = fake(vec![answer.to_string(), answer.to_string()]);
        let client = Client::new(ClientConfig::new());
        let mut call = Call::get(format!("http://{address}/").as_str());
        call.max_body = Some(10);
        assert_eq!(
            client.send(&call),
            Err(HttpError::TooLarge(10)),
            "{answer:?}"
        );
        call.max_body = Some(11);
        assert_eq!(client.send(&call).unwrap().text(), "hello world");
        thread.join().unwrap();
    }
}

#[test]
fn keeps_connections_and_replaces_closed_ones() {
    let server = start(Config::new());
    let client = Client::new(ClientConfig::new());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let counter = thread::spawn(move || {
        // Два запроса по одному соединению, затем сервер его закрывает.
        let ok = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
        let mut piece = [0u8; 1000];
        let (mut stream, _) = listener.accept().unwrap();
        for _ in 0..2 {
            assert!(stream.read(&mut piece).unwrap() > 0);
            stream.write_all(ok).unwrap();
        }
        // Третий запрос прочитан, но ответа нет: GET повторяется на новом соединении.
        assert!(stream.read(&mut piece).unwrap() > 0);
        drop(stream);
        let (mut stream, _) = listener.accept().unwrap();
        assert!(stream.read(&mut piece).unwrap() > 0);
        stream.write_all(ok).unwrap();
        // А POST мог что-то изменить, повторять его нельзя.
        assert!(stream.read(&mut piece).unwrap() > 0);
        drop(stream);
        listener.set_nonblocking(true).unwrap();
        thread::sleep(Duration::from_millis(100));
        assert!(listener.accept().is_err());
    });
    let url = format!("http://{address}/");
    for _ in 0..3 {
        assert_eq!(client.send(&Call::get(url.as_str())).unwrap().text(), "ok");
    }
    assert_eq!(
        client.send(&Call::post_json(url.as_str(), "{}")),
        Err(HttpError::Closed)
    );
    counter.join().unwrap();
    server.stop();
}

#[test]
fn reports_failures() {
    // Порт только что был занят и освобождён: там никого нет.
    let address = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let client = Client::new(ClientConfig::new());
    let get = |url: String| client.send(&Call::get(url.as_str()));
    assert!(matches!(
        get(format!("http://{address}/")),
        Err(HttpError::Connect(_))
    ));
    assert!(matches!(
        get("http://nowhere.invalid/".to_string()),
        Err(HttpError::Connect(_))
    ));
    for url in [
        "",
        "/x",
        "localhost:80",
        "https://a/",
        "ftp://a/",
        "http://",
        "http:///x",
        "http://a:b/",
        "http://a:99999/",
        "http://u:p@a/",
        "http://a b/",
    ] {
        assert!(
            matches!(get(url.to_string()), Err(HttpError::Usage(_))),
            "{url}"
        );
    }
    let mut call = Call::get("http://127.0.0.1/");
    call.headers.push("x", "a\r\nb: c");
    assert!(matches!(client.send(&call), Err(HttpError::Usage(_))));

    let server = start(Config::new());
    let begin = Instant::now();
    let mut call = Call::get(server.url("/slow").as_str());
    call.time = Some(Duration::from_millis(100));
    assert_eq!(client.send(&call), Err(HttpError::Timeout));
    assert!(begin.elapsed() < Duration::from_millis(400));
    // Ответ по капле: срок общий на весь запрос.
    call.url = server.url("/wait");
    assert_eq!(client.send(&call), Err(HttpError::Timeout));
    server.stop();
}

#[test]
fn serves_many_threads() {
    let server = start(Config::new());
    let client = Client::new(ClientConfig::new());
    thread::scope(|scope| {
        for number in 0..16 {
            let client = &client;
            let server = &server;
            scope.spawn(move || {
                for i in 0..200 {
                    let body = format!("{number}-{i}-{}", "x".repeat(i * 10));
                    let call = Call::post_json(server.url("/echo").as_str(), body.as_str());
                    assert_eq!(client.send(&call).unwrap().text(), body);
                }
            });
        }
    });
    assert_eq!(server.state.requests.load(Ordering::SeqCst), 3200);
    assert_eq!(server.stop(), 0);
}
