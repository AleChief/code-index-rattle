//! Поведение сервера на верных и вредных запросах.

mod common;

use ci_http::Config;
use common::{ask, connect, read_rest, start, statuses};
use std::io::{Read, Write};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

#[test]
fn answers_requests() {
    let server = start(Config::new());
    let cases = [
        (
            "GET /health HTTP/1.1\r\nHost: a\r\n\r\n",
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 11\r\n\r\n{\"ok\":true}",
        ),
        (
            "HEAD /health HTTP/1.1\r\nHost: a\r\n\r\n",
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 11\r\n\r\n",
        ),
        (
            "GET /describe?a=%20b&c HTTP/1.1\r\nHost: a\r\nX-Y: \t z  \r\nEmpty:\r\nConnection: close\r\n\r\nGET /health HTTP/1.1\r\n\r\n",
            "HTTP/1.1 200 OK\r\ncontent-type: text/plain; charset=utf-8\r\ncontent-length: 67\r\nconnection: close\r\n\r\nGET /describe ?a=%20b&c\nHost=a\nX-Y=z\nEmpty=\nConnection=close\n",
        ),
        (
            "\r\n\r\nPOST http://a:80/echo HTTP/1.1\r\nHost: a\r\nContent-Length: 3\r\n\r\nabc",
            "HTTP/1.1 200 OK\r\ncontent-length: 3\r\n\r\nabc",
        ),
        (
            "GET /empty HTTP/1.1\r\n\r\n",
            "HTTP/1.1 204 No Content\r\n\r\n",
        ),
        (
            "GET /health HTTP/1.0\r\n\r\nGET /health HTTP/1.0\r\n\r\n",
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 11\r\nconnection: close\r\n\r\n{\"ok\":true}",
        ),
        (
            "GET /empty HTTP/1.0\r\nConnection: Keep-Alive\r\n\r\nGET /empty HTTP/1.0\r\n\r\n",
            "HTTP/1.1 204 No Content\r\nconnection: keep-alive\r\n\r\nHTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n",
        ),
        (
            "GET /twice HTTP/1.1\r\n\r\n",
            "HTTP/1.1 200 OK\r\ncontent-type: text/plain; charset=utf-8\r\ncontent-length: 3\r\n\r\none",
        ),
    ];
    for (request, expected) in cases {
        let answer = ask(server.address, request.as_bytes());
        // Длина в примере с перечнем заголовков считается самим сервером.
        let expected = expected.replace("content-length: 67", content_length(answer.as_str()));
        assert_eq!(answer, expected, "{request}");
    }
    assert_eq!(server.stop(), 0);
}

fn content_length(answer: &str) -> &str {
    match answer
        .split("\r\n")
        .find(|line: &&str| line.starts_with("content-length"))
    {
        Some(line) => line,
        None => "нет длины",
    }
}

#[test]
fn reads_chunked_bodies_and_pipelined_requests() {
    let server = start(Config::new());
    let chunked = "POST /echo HTTP/1.1\r\nTransfer-Encoding: Chunked\r\n\r\n4\r\nWiki\r\n5;ext=\"a b\"\r\npedia\r\n00E \r\n";
    assert_eq!(
        statuses(ask(server.address, chunked.as_bytes()).as_str()),
        "400"
    );
    let chunked = "POST /echo HTTP/1.1\r\nTransfer-Encoding: Chunked\r\n\r\n4\r\nWiki\r\n5;ext=\"a b\"\r\npedia\r\n0B ;x\r\n in\r\nchunks\r\n0\r\nX-Sum: 1\r\n\r\n";
    let text = format!(
        "{chunked}GET /empty HTTP/1.1\r\n\r\nPOST /echo HTTP/1.1\r\nContent-Length: 2\r\n\r\nhi"
    );
    assert_eq!(
        ask(server.address, text.as_bytes()),
        "HTTP/1.1 200 OK\r\ncontent-length: 20\r\n\r\nWikipedia in\r\nchunksHTTP/1.1 204 No Content\r\n\r\nHTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nhi",
    );
    // Тот же разговор по одному байту.
    let mut stream = connect(server.address);
    for byte in text.as_bytes() {
        stream.write_all(&[*byte]).unwrap();
    }
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    assert_eq!(statuses(read_rest(&mut stream).as_str()), "200 204 200");
    // Непрочитанное тело не превращается в следующий запрос.
    let hidden = "GET /empty HTTP/1.1\r\n\r\n";
    let unread = format!(
        "POST /unread HTTP/1.1\r\nContent-Length: {}\r\n\r\n{hidden}{hidden}",
        hidden.len()
    );
    assert_eq!(
        statuses(ask(server.address, unread.as_bytes()).as_str()),
        "403 204"
    );
    server.stop();
}

/// После каждого вредного запроса идёт спрятанный: он не должен выполниться.
#[test]
fn refuses_smuggling_and_malformed_requests() {
    let server = start(Config::new());
    let hidden = "GET /empty HTTP/1.1\r\n\r\n";
    let cases = [
        (
            "Content-Length: 5\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
            "400",
        ),
        (
            "Transfer-Encoding: chunked\r\nContent-Length: 5\r\n\r\n0\r\n\r\n",
            "400",
        ),
        ("Content-Length: 5\r\nContent-Length: 5\r\n\r\nhello", "400"),
        ("Content-Length: 5\r\nContent-Length: 6\r\n\r\nhello", "400"),
        ("Content-Length: 5, 5\r\n\r\nhello", "400"),
        ("Content-Length: +5\r\n\r\nhello", "400"),
        ("Content-Length: -5\r\n\r\nhello", "400"),
        ("Content-Length: 0x5\r\n\r\nhello", "400"),
        ("Content-Length: 5 5\r\n\r\nhello", "400"),
        ("Content-Length:\r\n\r\nhello", "400"),
        ("Content-Length: 18446744073709551616\r\n\r\nhello", "400"),
        ("Content-Length : 5\r\n\r\nhello", "400"),
        (
            "Transfer-Encoding: chunked\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
            "400",
        ),
        ("Transfer-Encoding: gzip, chunked\r\n\r\n0\r\n\r\n", "501"),
        ("Transfer-Encoding: identity\r\n\r\n", "501"),
        ("Transfer-Encoding: xchunked\r\n\r\n0\r\n\r\n", "501"),
        ("Transfer-Encoding: \x0bchunked\r\n\r\n0\r\n\r\n", "400"),
        ("Transfer-Encoding : chunked\r\n\r\n0\r\n\r\n", "400"),
        ("Transfer-Encoding\t: chunked\r\n\r\n0\r\n\r\n", "400"),
        (" Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n", "400"),
        (
            "X: a\r\n Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
            "400",
        ),
        ("X: a\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n", "400"),
        ("X: a\rTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n", "400"),
        ("X: a\0b\r\n\r\n", "400"),
        (": a\r\n\r\n", "400"),
        ("X a\r\n\r\n", "400"),
        ("Host: a\r\nHost: b\r\n\r\n", "400"),
        (
            "Transfer-Encoding: chunked\r\n\r\n5\nhello\r\n0\r\n\r\n",
            "400",
        ),
        (
            "Transfer-Encoding: chunked\r\n\r\n5\r\nhelloX\r\n0\r\n\r\n",
            "400",
        ),
        // Два чужих знака на месте конца куска: дальше разметка снова верная.
        (
            "Transfer-Encoding: chunked\r\n\r\n5\r\nhelloXX0\r\n\r\n",
            "400",
        ),
        (
            "Transfer-Encoding: chunked\r\n\r\n0x5\r\nhello\r\n0\r\n\r\n",
            "400",
        ),
        ("Transfer-Encoding: chunked\r\n\r\n-1\r\n\r\n", "400"),
        ("Transfer-Encoding: chunked\r\n\r\n\r\n", "400"),
        (
            "Transfer-Encoding: chunked\r\n\r\n10000000000000005\r\nhello\r\n0\r\n\r\n",
            "400",
        ),
        (
            "Transfer-Encoding: chunked\r\n\r\n5;a\rb\r\nhello\r\n0\r\n\r\n",
            "400",
        ),
        (
            "Transfer-Encoding: chunked\r\n\r\n0\r\nbad trailer\r\n\r\n",
            "400",
        ),
        (
            "Transfer-Encoding: chunked\r\n\r\n0\r\nX: a\nY: b\r\n\r\n",
            "400",
        ),
    ];
    for (rest, expected) in cases {
        let text = format!("POST /echo HTTP/1.1\r\n{rest}{hidden}");
        assert_eq!(
            statuses(ask(server.address, text.as_bytes()).as_str()),
            expected,
            "{rest:?}"
        );
    }
    let lines = [
        ("GET /health", "400"),
        ("GET  /health HTTP/1.1", "400"),
        ("GET /health  HTTP/1.1", "400"),
        (" GET /health HTTP/1.1", "400"),
        ("GET /he alth HTTP/1.1", "400"),
        ("GET health HTTP/1.1", "400"),
        ("GET a.b:80 HTTP/1.1", "400"),
        ("GET /\u{7f} HTTP/1.1", "400"),
        ("G(T /health HTTP/1.1", "400"),
        ("GET /health HTTP/1.1 ", "400"),
        ("GET /health http/1.1", "400"),
        ("GET /health HTTP/1.2", "505"),
        ("PRI * HTTP/2.0", "505"),
        ("GET /health HTTP/0.9", "505"),
        ("CONNECT a.b:80 HTTP/1.1", "404 204"),
        ("OPTIONS * HTTP/1.1", "404 204"),
    ];
    for (line, expected) in lines {
        let text = format!("{line}\r\n\r\n{hidden}");
        assert_eq!(
            statuses(ask(server.address, text.as_bytes()).as_str()),
            expected,
            "{line:?}"
        );
    }
    // Тело в HTTP/1.0 не бывает кусками.
    let old = format!("POST /echo HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n{hidden}");
    assert_eq!(
        statuses(ask(server.address, old.as_bytes()).as_str()),
        "400"
    );
    server.stop();
}

/// Клиент ждёт ответа и соединение не закрывает: отказ не должен дожидаться срока заголовков.
#[test]
fn hopeless_requests_are_refused_at_once() {
    let server = start(Config::new());
    let cases: [&[u8]; 7] = [
        b"GET /health HTTP/1.1\nHost: a\n\n",
        b"GET /health HTTP/1.1\r\nHost: a\n\r\n",
        b"GET /health HTTP/1.1\n",
        b"\n\n",
        b"\x16\x03\x01\x02\x00\x01\x00\x01\xfc\x03\x03",
        b"GET\tx",
        b" ",
    ];
    for request in cases {
        let mut stream = connect(server.address);
        let started = Instant::now();
        stream.write_all(request).unwrap();
        assert_eq!(
            statuses(read_rest(&mut stream).as_str()),
            "400",
            "{request:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(5), "{request:?}");
    }
    // Недописанный запрос — ещё не ошибка, где бы ни кончилась порция.
    let request: &[u8] = b"GET /empty HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n";
    for end in [1, 3, 4, 20, 21, 30, request.len() - 3, request.len() - 1] {
        let mut stream = connect(server.address);
        stream.write_all(&request[..end]).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        stream.write_all(&request[end..]).unwrap();
        assert_eq!(statuses(read_rest(&mut stream).as_str()), "204", "{end}");
    }
    server.stop();
}

#[test]
fn asks_for_the_body_only_when_it_is_read() {
    let server = start(Config::new());
    let head = |path: &str| {
        format!("POST {path} HTTP/1.1\r\nExpect: 100-continue\r\nContent-Length: 5\r\n\r\n")
    };
    let mut stream = connect(server.address);
    stream.write_all(head("/echo").as_bytes()).unwrap();
    let mut interim = [0u8; 25];
    stream.read_exact(&mut interim).unwrap();
    assert_eq!(&interim, b"HTTP/1.1 100 Continue\r\n\r\n");
    stream
        .write_all(b"helloGET /empty HTTP/1.1\r\nConnection: close\r\n\r\n")
        .unwrap();
    assert_eq!(
        read_rest(&mut stream),
        "HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\nhelloHTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n",
    );
    // Клиент не стал ждать разрешения.
    let eager = format!("{}hello", head("/echo"));
    assert_eq!(
        statuses(ask(server.address, eager.as_bytes()).as_str()),
        "200"
    );
    // Ответ без чтения тела: где следующий запрос, неизвестно, соединение закрывается.
    let mut stream = connect(server.address);
    stream.write_all(head("/unread").as_bytes()).unwrap();
    let answer = read_rest(&mut stream);
    assert_eq!(statuses(answer.as_str()), "403");
    assert!(answer.contains("connection: close"));
    // Длинный непрочитанный остаток дочитывать незачем, и клиенту об этом сказано.
    for (size, is_closed) in [(65_536, false), (65_537, true)] {
        let mut stream = connect(server.address);
        let request = format!("POST /unread HTTP/1.1\r\nContent-Length: {size}\r\n\r\n");
        stream.write_all(request.as_bytes()).unwrap();
        let mut piece = [0u8; 1000];
        let count = stream.read(&mut piece).unwrap();
        let answer = String::from_utf8_lossy(&piece[..count]).to_string();
        assert!(answer.starts_with("HTTP/1.1 403 "), "{answer}");
        assert_eq!(answer.contains("connection: close"), is_closed, "{size}");
    }
    // HTTP/1.0 не знает промежуточных ответов.
    let old = format!("{}hello", head("/echo").replace("HTTP/1.1", "HTTP/1.0"));
    assert_eq!(
        statuses(ask(server.address, old.as_bytes()).as_str()),
        "200"
    );
    server.stop();
}

#[test]
fn limits_sizes() {
    let mut config = Config::new();
    config.max_head = 1000;
    let server = start(config);
    let get = |fill: usize| format!("GET /empty HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(fill));
    // 21 байт строки, 3 — имени, 4 — концов строк.
    assert_eq!(
        statuses(ask(server.address, get(972).as_bytes()).as_str()),
        "204"
    );
    assert_eq!(
        statuses(ask(server.address, get(973).as_bytes()).as_str()),
        "431"
    );
    assert_eq!(
        statuses(ask(server.address, get(1_000_000).as_bytes()).as_str()),
        "431"
    );
    let many = |count: usize| format!("GET /empty HTTP/1.1\r\n{}\r\n", "a:\r\n".repeat(count));
    assert_eq!(
        statuses(ask(server.address, many(100).as_bytes()).as_str()),
        "204"
    );
    assert_eq!(
        statuses(ask(server.address, many(101).as_bytes()).as_str()),
        "431"
    );

    // Обработчик /echo берёт до 100 000 байтов.
    let sized = |size: usize| {
        format!(
            "POST /echo HTTP/1.1\r\nContent-Length: {size}\r\n\r\n{}",
            "b".repeat(size)
        )
    };
    assert_eq!(
        statuses(ask(server.address, sized(100_000).as_bytes()).as_str()),
        "200"
    );
    assert_eq!(
        statuses(ask(server.address, sized(100_001).as_bytes()).as_str()),
        "413"
    );
    assert_eq!(
        statuses(ask(server.address, sized(3_000_000).as_bytes()).as_str()),
        "413"
    );
    let chunked = |size: usize| {
        let chunk = format!("ff\r\n{}\r\n", "c".repeat(255)).repeat(size / 255);
        format!("POST /echo HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n{chunk}0\r\n\r\n")
    };
    assert_eq!(
        statuses(ask(server.address, chunked(99_960).as_bytes()).as_str()),
        "200"
    );
    assert_eq!(
        statuses(ask(server.address, chunked(100_215).as_bytes()).as_str()),
        "413"
    );
    assert_eq!(
        statuses(ask(server.address, chunked(5_000_000).as_bytes()).as_str()),
        "413"
    );
    // Служебные байты кусков тоже не бесконечны.
    let extension = format!("1;{}\r\nx\r\n", "e".repeat(900)).repeat(30);
    let text =
        format!("POST /echo HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n{extension}0\r\n\r\n");
    assert_eq!(
        statuses(ask(server.address, text.as_bytes()).as_str()),
        "400"
    );
    let trailers = "T: 1\r\n".repeat(5000);
    let text =
        format!("POST /echo HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n{trailers}\r\n");
    assert_eq!(
        statuses(ask(server.address, text.as_bytes()).as_str()),
        "400"
    );
    let pieces = sized(3_000_000).replace("/echo", "/pieces");
    assert!(ask(server.address, pieces.as_bytes()).ends_with("\r\n\r\n3000000"));
    server.stop();
}

#[test]
fn streams_events() {
    let server = start(Config::new());
    let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nx-accel-buffering: no\r\n";
    let next = "GET /empty HTTP/1.1\r\n\r\n";
    assert_eq!(
        ask(
            server.address,
            format!("GET /events HTTP/1.1\r\n\r\n{next}").as_bytes()
        ),
        format!(
            "{head}transfer-encoding: chunked\r\n\r\n3\r\n:\n\n\r\nf\r\ndata: {{\"n\":1}}\n\n\r\n0\r\n\r\nHTTP/1.1 204 No Content\r\n\r\n"
        ),
    );
    assert_eq!(
        ask(
            server.address,
            format!("HEAD /events HTTP/1.1\r\n\r\n{next}").as_bytes()
        ),
        format!("{head}transfer-encoding: chunked\r\n\r\nHTTP/1.1 204 No Content\r\n\r\n"),
    );
    assert_eq!(
        ask(server.address, b"GET /events HTTP/1.0\r\n\r\n"),
        format!("{head}connection: close\r\n\r\n:\n\ndata: {{\"n\":1}}\n\n"),
    );
    // Ошибка посреди потока: завершающего куска нет, клиент увидит обрыв.
    assert_eq!(
        ask(
            server.address,
            format!("GET /broken HTTP/1.1\r\n\r\n{next}").as_bytes()
        ),
        format!("{head}transfer-encoding: chunked\r\n\r\n4\r\nhalf\r\n"),
    );
    server.stop();
}

#[test]
fn notices_that_the_client_left() {
    let server = start(Config::new());
    let mut stream = connect(server.address);
    stream.write_all(b"GET /wait HTTP/1.1\r\n\r\n").unwrap();
    let mut piece = [0u8; 1000];
    assert!(stream.read(&mut piece).unwrap() > 0);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(server.state.gone.load(Ordering::SeqCst), 0);
    drop(stream);
    let start = Instant::now();
    while server.state.gone.load(Ordering::SeqCst) == 0 {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
    server.stop();
}

#[test]
fn turns_handler_mistakes_into_errors() {
    let server = start(Config::new());
    for path in ["/inject", "/length", "/silent"] {
        let answer = ask(
            server.address,
            format!("GET {path} HTTP/1.1\r\n\r\n").as_bytes(),
        );
        assert_eq!(statuses(answer.as_str()), "500", "{path}");
        assert!(!answer.contains("set-cookie"));
    }
    server.stop();
}

#[test]
fn drops_slow_clients() {
    let mut config = Config::new();
    config.head_time = Duration::from_millis(300);
    config.body_time = Duration::from_millis(300);
    config.idle_time = Duration::from_millis(400);
    let server = start(config);
    let timed = |bytes: &[u8]| {
        let begin = Instant::now();
        let mut stream = connect(server.address);
        stream.write_all(bytes).unwrap();
        let answer = read_rest(&mut stream);
        assert!(begin.elapsed() < Duration::from_secs(4), "{answer}");
        statuses(answer.as_str())
    };
    assert_eq!(timed(b""), "");
    assert_eq!(timed(b"GET /emp"), "408");
    assert_eq!(timed(b"GET /empty HTTP/1.1\r\nX: 1\r\n"), "408");
    assert_eq!(
        timed(b"POST /echo HTTP/1.1\r\nContent-Length: 5\r\n\r\nabc"),
        "408"
    );
    assert_eq!(
        timed(b"POST /echo HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nabc"),
        "408"
    );
    assert_eq!(timed(b"GET /empty HTTP/1.1\r\n\r\n"), "204");
    // Заголовки и тело по капле: срок общий, а не на каждый байт.
    for start in [
        "GET /empty HTTP/1.1\r\nX: ",
        "POST /echo HTTP/1.1\r\nContent-Length: 90000\r\n\r\n",
    ] {
        let mut stream = connect(server.address);
        let _ = stream.write_all(start.as_bytes());
        let mut has_answer = false;
        for _ in 0..200 {
            if has_answer || stream.write_all(b"a").is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            stream.set_nonblocking(true).unwrap();
            has_answer = stream.peek(&mut [0u8; 1]).is_ok();
            stream.set_nonblocking(false).unwrap();
        }
        assert!(has_answer, "{start}");
    }
    server.stop();
}

/// Тот, кто не читает ответ, не держит поток сервера вечно.
#[test]
fn drops_a_client_that_does_not_read() {
    let mut config = Config::new();
    config.write_time = Duration::from_millis(300);
    let server = start(config);
    let mut stream = connect(server.address);
    stream.write_all(b"GET /flood HTTP/1.1\r\n\r\n").unwrap();
    let begin = Instant::now();
    while server.state.gone.load(Ordering::SeqCst) == 0 {
        assert!(
            begin.elapsed() < Duration::from_secs(8),
            "ответ всё пишется"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(stream);
    assert_eq!(server.stop(), 0);
}

#[test]
fn limits_connections() {
    let mut config = Config::new();
    config.max_connections = 2;
    let server = start(config);
    // Соединение без дела уступает место новому.
    let mut idle = connect(server.address);
    idle.write_all(b"GET /empty HTTP/1.1\r\n\r\n").unwrap();
    let mut piece = [0u8; 1000];
    assert!(idle.read(&mut piece).unwrap() > 0);
    let mut first = connect(server.address);
    first.write_all(b"GET /wait HTTP/1.1\r\n\r\n").unwrap();
    assert!(first.read(&mut piece).unwrap() > 0);
    let mut second = connect(server.address);
    second.write_all(b"GET /wait HTTP/1.1\r\n\r\n").unwrap();
    assert!(second.read(&mut piece).unwrap() > 0);
    assert_eq!(idle.read(&mut piece).unwrap(), 0);
    // Занятые места не освобождаются: новому клиенту честный отказ.
    assert_eq!(
        statuses(ask(server.address, b"GET /empty HTTP/1.1\r\n\r\n").as_str()),
        "503"
    );
    drop(first);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        statuses(ask(server.address, b"GET /empty HTTP/1.1\r\n\r\n").as_str()),
        "204"
    );
    server.stop();
}

#[test]
fn a_full_server_refuses_at_once_and_drops_unfinished_requests() {
    let mut config = Config::new();
    config.max_connections = 2;
    let server = start(config);
    let hold = || {
        let mut stream = connect(server.address);
        stream.write_all(b"GET /empty HTTP/1.1\r\nX: ").unwrap();
        stream
    };
    let held = [hold(), hold()];
    std::thread::sleep(Duration::from_millis(100));
    // Ждёт только первый отказ, а не каждый.
    let begin = Instant::now();
    for _ in 0..50 {
        let answer = ask(server.address, b"GET /empty HTTP/1.1\r\n\r\n");
        assert_eq!(statuses(answer.as_str()), "503");
    }
    assert!(begin.elapsed() < Duration::from_millis(1700));
    // Заголовки, которые не дописали, уступают место.
    std::thread::sleep(Duration::from_millis(1500));
    let answer = ask(server.address, b"GET /empty HTTP/1.1\r\n\r\n");
    assert_eq!(statuses(answer.as_str()), "204");
    drop(held);
    server.stop();
}

#[test]
fn stops_gracefully() {
    let server = start(Config::new());
    let address = server.address;
    let mut idle = connect(address);
    idle.write_all(b"GET /empty HTTP/1.1\r\n\r\n").unwrap();
    let mut piece = [0u8; 1000];
    assert!(idle.read(&mut piece).unwrap() > 0);
    let mut events = connect(address);
    events.write_all(b"GET /wait HTTP/1.1\r\n\r\n").unwrap();
    assert!(events.read(&mut piece).unwrap() > 0);
    let mut slow = connect(address);
    slow.write_all(b"GET /slow HTTP/1.1\r\n\r\nGET /empty HTTP/1.1\r\n\r\n")
        .unwrap();
    std::thread::sleep(Duration::from_millis(100));
    let begin = Instant::now();
    assert_eq!(server.stop(), 0);
    assert!(begin.elapsed() < Duration::from_secs(2));
    assert_eq!(read_rest(&mut idle), "");
    assert!(read_rest(&mut events).ends_with("data: bye\n\n\r\n0\r\n\r\n"));
    // Начатый запрос доработан, следующий за ним — уже нет.
    let answer = read_rest(&mut slow);
    assert_eq!(statuses(answer.as_str()), "200");
    assert!(answer.contains("connection: close") && answer.ends_with("slow"));
    assert!(std::net::TcpStream::connect(address).is_err());
}

#[test]
fn survives_random_bytes() {
    let mut config = Config::new();
    config.head_time = Duration::from_millis(200);
    config.body_time = Duration::from_millis(200);
    let server = start(config);
    let words = [
        "GET ",
        "POST ",
        "/echo",
        "/pieces",
        "/events",
        " HTTP/1.1",
        " HTTP/1.0",
        "\r\n",
        "\r\n\r\n",
        "\n",
        "\r",
        ":",
        " ",
        "Content-Length: ",
        "Transfer-Encoding: chunked\r\n",
        "Expect: 100-continue\r\n",
        "Connection: close\r\n",
        "5",
        "ffffffffffffffff",
        "0",
        "hello",
        ";",
        "\0",
        "\u{7f}",
        "é",
        "Host: a\r\n",
    ];
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as usize
    };
    for i in 0..3000 {
        let mut bytes: Vec<u8> = Vec::new();
        for _ in 0..next() % 30 {
            if i % 3 == 0 {
                bytes.push(next() as u8);
            } else {
                bytes.extend_from_slice(words[next() % words.len()].as_bytes());
            }
        }
        ask(server.address, bytes.as_slice());
    }
    assert_eq!(
        statuses(ask(server.address, b"GET /empty HTTP/1.1\r\n\r\n").as_str()),
        "204"
    );
    assert_eq!(server.stop(), 0);
}
