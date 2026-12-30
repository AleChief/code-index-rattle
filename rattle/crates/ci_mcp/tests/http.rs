//! Сервер по HTTP: сессии, проверки запросов, уведомления, несколько клиентов.
//! Полная сверка с оригиналом — `compare/ci_mcp/protocol.py`; здесь её опорные случаи.

mod common;

use ci_json::Json;
use common::web::{Client, HELLO, Home, send, wait};
use std::io::{Read, Write};

const FILES: [(&str, &str); 2] = [
    (
        "a.py",
        "def helper(x):\n    return x\n\n\ndef first():\n    return helper(1)\n\n\ndef second():\n    return helper(2)\n",
    ),
    ("notes.md", "# notes\nhelper\n"),
];
const CALLERS: &str = r#"{"repo":"r","function_name":"helper"}"#;
const PING: &str = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;

/// Сервер одной папки без демона.
fn start(name: &str, extra: &str) -> (Home, u16) {
    let mut home = Home::new(name);
    home.repo("r", &FILES);
    home.configure(extra, &["r"]);
    let port = home.start_serve(&[]);
    (home, port)
}

fn rows(answer: &Json) -> usize {
    answer.get("result").unwrap().as_array().unwrap().len()
}

fn tools(client: &Client) -> Vec<String> {
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    let message = client.post(body).message();
    let list = message.get("result").unwrap().get("tools").unwrap();
    let mut out = Vec::new();
    for tool in list.as_array().unwrap() {
        out.push(tool.get("name").unwrap().as_str().unwrap().to_string());
    }
    out
}

#[test]
fn wrong_requests_are_refused_like_by_the_original() {
    let (_home, port) = start("requests", "");
    let json = ("Content-Type", "application/json");
    let accept = ("Accept", "application/json, text/event-stream");
    let stream = ("Accept", "text/event-stream");
    for (start, headers, body, status, text) in [
        (
            "POST /mcp",
            &[json, accept][..],
            HELLO,
            200,
            "\"serverInfo\"",
        ),
        (
            "PUT /mcp",
            &[json, accept],
            HELLO,
            405,
            "Method Not Allowed",
        ),
        ("POST /", &[json, accept], HELLO, 404, ""),
        (
            "POST /mcp",
            &[json, ("Accept", "application/json")],
            HELLO,
            406,
            "Not Acceptable: Client must accept both application/json and text/event-stream",
        ),
        (
            "POST /mcp",
            &[("Content-Type", "text/plain"), accept],
            HELLO,
            415,
            "Unsupported Media Type: Content-Type must be application/json",
        ),
        (
            "POST /mcp",
            &[json, accept],
            "nope",
            415,
            "fail to deserialize request body expected ident at line 1 column 2",
        ),
        (
            "POST /mcp",
            &[json, accept, ("Host", "evil.example")],
            HELLO,
            403,
            "Forbidden: Host header is not allowed",
        ),
        // Чужой источник отклоняется и без списка разрешённых (Р73).
        (
            "POST /mcp",
            &[json, accept, ("Origin", "http://evil.example")],
            HELLO,
            403,
            "Forbidden: Origin header is not allowed",
        ),
        (
            "POST /mcp",
            &[json, accept, ("Origin", "http://localhost:3000")],
            HELLO,
            200,
            "\"serverInfo\"",
        ),
        (
            "POST /mcp",
            &[json, accept, ("Mcp-Session-Id", "nope")],
            PING,
            404,
            "Not Found: Session not found",
        ),
        (
            "POST /mcp",
            &[json, accept, ("MCP-Protocol-Version", "1999")],
            PING,
            400,
            "Bad Request: Unsupported MCP-Protocol-Version: 1999",
        ),
        (
            "GET /mcp",
            &[stream],
            "",
            400,
            "Bad Request: Session ID is required",
        ),
        (
            "GET /mcp",
            &[stream, ("Mcp-Session-Id", "nope")],
            "",
            404,
            "Not Found: Session not found",
        ),
    ] {
        let reply = send(port, start, headers, body);
        assert_eq!(reply.status, status, "{start} {headers:?}: {}", reply.body);
        assert!(
            reply.body.contains(text),
            "{start} {headers:?}: {}",
            reply.body
        );
    }
}

/// Версия 2026-07-28 работает без сессии, и заголовки обязаны совпадать с телом: по ним
/// решает посредник. Тексты отказов сняты с оригинала.
#[test]
fn a_request_without_a_session_names_its_method_in_the_headers() {
    let (_home, port) = start("inline", "");
    let meta = r#""_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"t","version":"1"},"io.modelcontextprotocol/clientCapabilities":{}}"#;
    let list = format!(r#"{{"jsonrpc":"2.0","id":7,"method":"tools/list","params":{{{meta}}}}}"#);
    let call = format!(
        r#"{{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{{"name":"stat_file","arguments":{{"repo":"r","path":"a.py"}},{meta}}}}}"#
    );
    let note = r#"{"jsonrpc":"2.0","method":"notifications/x"}"#.to_string();
    let version = ("MCP-Protocol-Version", "2026-07-28");
    let method = |name| ("Mcp-Method", name);
    for (headers, body, status, text) in [
        (
            &[version, method("tools/list")][..],
            &list,
            200,
            "\"tools\":[{",
        ),
        (
            &[version],
            &list,
            400,
            r#"{"code":-32020,"message":"missing required Mcp-Method header"}"#,
        ),
        (
            &[version, method("ping")],
            &list,
            400,
            r#"{"code":-32020,"message":"Mcp-Method header `ping` does not match body method `tools/list`"}"#,
        ),
        (
            &[version, method("tools/list"), method("tools/list")],
            &list,
            400,
            r#"{"code":-32020,"message":"duplicate Mcp-Method header"}"#,
        ),
        (
            &[version, method("tools/call"), ("Mcp-Name", "stat_file")],
            &call,
            200,
            "\"structuredContent\":{",
        ),
        (
            &[version, method("tools/call")],
            &call,
            400,
            r#"{"code":-32020,"message":"missing required Mcp-Name header for `tools/call`"}"#,
        ),
        (
            &[version, method("tools/call"), ("Mcp-Name", "read_file")],
            &call,
            400,
            r#"{"code":-32020,"message":"Mcp-Name header `read_file` does not match body value `stat_file`"}"#,
        ),
        (
            &[method("tools/list")],
            &list,
            400,
            r#"{"code":-32020,"message":"request _meta protocolVersion requires MCP-Protocol-Version header"}"#,
        ),
        (&[version, method("notifications/x")], &note, 202, ""),
        (
            &[version],
            &note,
            400,
            r#"{"code":-32020,"message":"missing required Mcp-Method header"}"#,
        ),
    ] {
        let mut all = vec![
            ("Content-Type", "application/json"),
            ("Accept", "application/json, text/event-stream"),
        ];
        all.extend_from_slice(headers);
        let reply = send(port, "POST /mcp", &all, body);
        assert_eq!(reply.status, status, "{headers:?}: {}", reply.body);
        assert!(reply.body.contains(text), "{headers:?}: {}", reply.body);
    }
}

/// Клиент, потерявший ответ вместе с соединением, получает его по номеру события.
#[test]
fn a_lost_answer_is_repeated_by_its_event_number() {
    let (_home, port) = start("repeat", "");
    let client = Client::connect(port);
    let reply = client.post(PING);
    let answer = "data: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\nid: 1/0\n\n";
    assert!(reply.body.ends_with(answer), "{}", reply.body);
    let ask = |event: &str| {
        let headers = [
            ("Accept", "text/event-stream"),
            ("Mcp-Session-Id", client.session.as_str()),
            ("Last-Event-ID", event),
        ];
        let again = send(port, "GET /mcp", &headers, "");
        assert_eq!(again.status, 200, "{event}: {}", again.body);
        again.body
    };
    assert_eq!(ask("0/0"), reply.body);
    // Всё уже получено; такого запроса не было.
    assert_eq!(ask("1/0"), "");
    assert_eq!(ask("0/9"), "");
}

/// Поток уведомлений простоявшей сессии закрывается, как у оригинала, и не держит место.
#[test]
fn the_stream_of_an_idle_session_is_closed() {
    let (_home, port) = start("idle-stream", "[mcp.sessions]\nidle_sec = 1");
    let mut listener = Client::connect(port).listen();
    assert_eq!(listener.wait("никогда"), None);
}

#[test]
fn a_session_lives_until_it_is_deleted() {
    let (_home, port) = start("session", "");
    let client = Client::connect(port);
    let reply = client.post(PING);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("content-type"), Some("text/event-stream"));
    assert_eq!(
        reply.message().to_text(),
        r#"{"jsonrpc":"2.0","id":1,"result":{}}"#
    );
    let mut listener = client.listen();
    let other = Client::connect(port);
    let headers = [("Mcp-Session-Id", client.session.as_str())];
    assert_eq!(send(port, "DELETE /mcp", &headers, "").status, 202);
    assert_eq!(listener.wait("никогда"), None, "поток закрыт вместе с ней");
    assert_eq!(client.post(PING).status, 404);
    assert_eq!(other.post(PING).status, 200);
}

#[test]
fn listeners_hear_about_a_new_list_of_tools() {
    let (home, port) = start("notices", "");
    let clients = [Client::connect(port), Client::connect(port)];
    let mut listeners = [clients[0].listen(), clients[1].listen()];
    let has_bsl = |client: &Client| tools(client).contains(&"get_object_structure".to_string());
    assert!(!has_bsl(&clients[0]));
    // Без перезапуска меняются языки и git, как у оригинала.
    home.configure("", &["r=bsl"]);
    for listener in &mut listeners {
        listener.wait("notifications/tools/list_changed").unwrap();
    }
    assert!(has_bsl(&clients[0]) && has_bsl(&clients[1]));
    home.configure("", &["r"]);
    listeners[0]
        .wait("notifications/tools/list_changed")
        .unwrap();
    assert!(!has_bsl(&clients[0]));
}

/// Демон сообщает об изменившихся файлах; в ответе — сколько их принято.
#[test]
fn notices_about_files_are_counted() {
    let (_home, port) = start("invalidate", "");
    let headers = [("Content-Type", "application/json")];
    let ask = |path: &str, body: &str| send(port, path, &headers, body);
    let reply = ask(
        "POST /invalidate",
        r#"{"repo":"r","file_paths":["a.py",5,"b.py","c.py"]}"#,
    );
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, r#"{"files":3,"removed":0,"repo":"r"}"#);
    let reply = ask(
        "POST /mark-dirty",
        r#"{"repo":"r","files":[{"path":"a.py","mtime":1},{"path":"b.py"}]}"#,
    );
    assert_eq!(reply.body, r#"{"marked":1,"ok":true,"repo":"r"}"#);
}

/// Оборванное и испорченное тело — не длинное: 413 советовал бы его уменьшить.
#[test]
fn a_broken_body_is_not_called_too_long() {
    let (_home, port) = start("broken-body", "");
    let ask = |rest: &str| {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let head =
            "POST /mark-dirty HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n";
        stream
            .write_all(format!("{head}{rest}").as_bytes())
            .unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    };
    for (rest, status, reason) in [
        (
            "Content-Length: 50\r\n\r\n{}",
            400,
            "соединение закрыто другой стороной",
        ),
        (
            "Transfer-Encoding: chunked\r\n\r\nzz\r\n{}\r\n0\r\n\r\n",
            400,
            "invalid chunk size",
        ),
        (
            "Content-Length: 999999999\r\n\r\n{}",
            413,
            "length limit exceeded",
        ),
    ] {
        let answer = ask(rest);
        assert!(
            answer.starts_with(&format!("HTTP/1.1 {status} ")) && answer.ends_with(reason),
            "{rest}: {answer}"
        );
    }
}

/// Пределы тела те же, что у оригинала: 4 МиБ у `/mcp` и 2 МиБ у служебных адресов. Отказ
/// приходит по объявленной длине, самого тела сервер не ждёт.
#[test]
fn a_body_over_the_limit_is_refused_by_its_declared_length() {
    let (_home, port) = start("body-limit", "");
    let ask = |path: &str, length: usize| {
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let head = format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\n\
             Accept: application/json, text/event-stream\r\nContent-Length: {length}\r\n\r\n{{"
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    };
    for (path, limit, reason) in [
        (
            "/mcp",
            4 * 1024 * 1024,
            "Payload Too Large: request body exceeds 4194304 bytes",
        ),
        (
            "/mark-dirty",
            2 * 1024 * 1024,
            "Failed to buffer the request body: length limit exceeded",
        ),
    ] {
        let answer = ask(path, limit + 1);
        assert!(
            answer.starts_with("HTTP/1.1 413 ") && answer.ends_with(reason),
            "{path}: {answer}"
        );
        // Тело ровно в предел сервер берётся читать, а клиент ушёл.
        let answer = ask(path, limit);
        assert!(!answer.contains("413"), "{path}: {answer}");
    }
}

#[test]
fn only_the_enabled_tools_are_listed_and_called() {
    let (_home, port) = start("enabled", "[tools]\nenabled = [\"health\", \"grep_code\"]");
    let client = Client::connect(port);
    let mut listed = tools(&client);
    listed.sort();
    assert_eq!(listed, ["grep_code", "health"]);
    let refused = client.call("stat_file", r#"{"repo":"r","path":"a.py"}"#);
    assert_eq!(
        refused.get("message").unwrap().as_str(),
        Some("tool 'stat_file' is disabled by [tools].enabled whitelist in daemon.toml")
    );
}

#[test]
fn open_streams_do_not_use_up_the_connections() {
    let (_home, port) = start("streams", "");
    let mut clients = Vec::new();
    let mut listeners = Vec::new();
    for _ in 0..300 {
        let client = Client::connect(port);
        listeners.push(client.listen());
        clients.push(client);
    }
    assert_eq!(clients[0].post(PING).status, 200);
    assert_eq!(Client::connect(port).post(PING).status, 200);
    // Место новым потокам уступили самые давние, их сессии живы.
    assert_eq!(listeners[0].wait("никогда"), None);
    listeners[0] = clients[0].listen();
}

#[test]
fn many_clients_are_served_at_once() {
    let (_home, port) = start("clients", "[mcp]\ndedup_enabled = false");
    let mut workers = Vec::new();
    for _ in 0..8 {
        workers.push(std::thread::spawn(move || {
            let client = Client::connect(port);
            for _ in 0..25 {
                assert_eq!(rows(&client.call("get_callers", CALLERS)), 2);
            }
        }));
    }
    for worker in workers {
        worker.join().unwrap();
    }
}

#[test]
fn rows_are_not_delivered_to_a_session_twice() {
    let (_home, port) = start("dedup", "");
    let client = Client::connect(port);
    assert_eq!(rows(&client.call("get_callers", CALLERS)), 2);
    let again = client.call("get_callers", CALLERS);
    assert_eq!(rows(&again), 0);
    let mark = again.get("rows_elided_already_delivered").unwrap();
    assert_eq!(mark.as_i64(), Some(2));
    // Другая сессия и другой инструмент ничего из этого не получали.
    assert_eq!(rows(&Client::connect(port).call("get_callers", CALLERS)), 2);
    let callees = r#"{"repo":"r","function_name":"first"}"#;
    assert_eq!(rows(&client.call("get_callees", callees)), 1);
    // Клиент сжал контекст.
    let reply = send(port, "POST /dedup-reset", &[], "");
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(rows(&client.call("get_callers", CALLERS)), 2);
}

#[test]
fn a_deleted_session_leaves_no_history_of_rows() {
    let (_home, port) = start("dedup-deleted", "");
    let clients = [Client::connect(port), Client::connect(port)];
    for client in &clients {
        assert_eq!(rows(&client.call("get_callers", CALLERS)), 2);
    }
    let headers = [("Mcp-Session-Id", clients[0].session.as_str())];
    assert_eq!(send(port, "DELETE /mcp", &headers, "").status, 202);
    let reply = send(port, "POST /dedup-reset", &[], "");
    assert_eq!(reply.body, r#"{"ok":true,"sessions_reset":1}"#);
}

#[test]
fn dedup_can_be_switched_off() {
    let (_home, port) = start("dedup-off", "[mcp]\ndedup_enabled = false");
    let client = Client::connect(port);
    for _ in 0..3 {
        assert_eq!(rows(&client.call("get_callers", CALLERS)), 2);
    }
}

#[test]
fn the_default_repository_comes_from_the_settings() {
    let mut home = Home::new("default");
    home.repo("one", &FILES);
    home.repo("two", &[("b.py", "def other():\n    pass\n")]);
    home.configure("", &["one", "two"]);
    let port = home.start_serve(&[]);
    let call = |port: u16| Client::connect(port).call("stat_file", r#"{"path":"b.py"}"#);
    let refused = call(port);
    let message = refused.get("message").unwrap().as_str().unwrap();
    assert!(
        message.starts_with("не передан параметр 'repo'. Доступные: "),
        "{message}"
    );
    home.configure("[mcp]\ndefault_repo = \"two\"", &["one", "two"]);
    let port = home.start_serve(&[]);
    assert_eq!(call(port).get("exists").unwrap().as_bool(), Some(true));
}

#[test]
fn several_names_at_once_are_allowed_tool_by_tool() {
    let (_home, port) = start("mass", "[mcp]\nmass_mode_tools = [\"get_function\"]");
    let client = Client::connect(port);
    let names = r#"{"repo":"r","names":["first","absent","second"]}"#;
    let answer = client.call("get_function", names);
    let results = answer.get("results").unwrap().as_array().unwrap();
    let found: Vec<usize> = results.iter().map(rows).collect();
    assert_eq!(found, [1, 0, 1]);

    let refused = client.call("get_class", names);
    let message = refused.get("message").unwrap().as_str().unwrap();
    assert!(message.contains("[mcp].mass_mode_tools"), "{message}");

    let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    let message = client.post(body).message();
    let list = message.get("result").unwrap().get("tools").unwrap();
    for tool in list.as_array().unwrap() {
        let name = tool.get("name").unwrap().as_str().unwrap();
        let schema = tool.get("inputSchema").unwrap();
        let has_names = schema.get("properties").unwrap().get("names").is_some();
        assert_eq!(has_names, name == "get_function", "{name}");
    }
}

/// `--path` без `--config` не читает `daemon.toml`; сервер говорит, что пропустил.
#[test]
fn health_tells_about_ignored_settings() {
    let mut home = Home::new("ignored");
    let root = home.repo("r", &FILES);
    home.configure("[mcp]\ndedup_enabled = false", &[]);
    let port = home.start_serve(&["--path", root.as_str()]);
    let warning = |port: u16| {
        let health = Client::connect(port).call("health", "{}");
        health.get("mcp").unwrap().get("config_warning").cloned()
    };
    let text = warning(port).unwrap().to_text();
    assert!(text.contains("--config"), "{text}");

    home.configure("", &[]);
    let port = home.start_serve(&["--path", root.as_str()]);
    assert_eq!(warning(port), None);
}

/// Адрес машины в сети; `None` — сети нет.
fn own_address() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    // Пакеты не отправляются: адрес нужен, только чтобы система выбрала интерфейс.
    socket.connect("192.0.2.1:9").ok()?;
    let address = socket.local_addr().ok()?.ip();
    if address.is_loopback() {
        return None;
    }
    Some(address.to_string())
}

#[test]
fn a_federated_server_answers_only_addresses_from_its_list() {
    let Some(own) = own_address() else {
        let test = "a_federated_server_answers_only_addresses_from_its_list";
        common::skipped(test, "у машины нет адреса, кроме 127.0.0.1");
        return;
    };
    let mut home = Home::new("addresses");
    home.repo("r", &FILES);
    home.configure("", &["r"]);
    let file = format!("{}/serve.toml", home.dir);
    let status = |home: &mut Home, me: &str| {
        let text = format!("[me]\nip = \"{me}\"\n[[paths]]\nalias = \"r\"\nip = \"{me}\"\n");
        std::fs::write(file.as_str(), text).unwrap();
        let port = home.start_serve(&["--host", "0.0.0.0", "--serve-config", file.as_str()]);
        let mut stream = std::net::TcpStream::connect((own.as_str(), port)).unwrap();
        let request =
            format!("GET /cache-stats HTTP/1.1\r\nHost: {own}\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        // Своей машине сервер отвечает всегда.
        assert_eq!(send(port, "GET /cache-stats", &[], "").status, 200);
        answer
    };
    let answer = status(&mut home, "127.0.0.1");
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    let body = format!("{{\"error\":\"forbidden\",\"peer\":\"{own}\"}}");
    assert!(answer.ends_with(body.as_str()), "{answer}");
    let answer = status(&mut home, own.as_str());
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}

/// Поиск, который не уложился в срок, отдаёт найденное и больше не работает.
#[test]
fn a_search_that_is_late_returns_a_part() {
    let mut home = Home::new("late-search");
    // Поиск проверяет срок между файлами, поэтому один файл мал, а все вместе — нет. Буквы
    // вразнобой и образец ниже дают столько состояний, что автомат не поспевает: 19 МБ — это
    // десятки секунд на любой машине.
    let mut files = Vec::new();
    let mut random = 1u32;
    for at in 0..1000 {
        let mut text = "c d\n".to_string();
        for _ in 0..20 {
            for _ in 0..960 {
                random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                text.push(if random >> 16 & 1 == 0 { 'a' } else { 'b' });
            }
            text.push('\n');
        }
        files.push((format!("{at:03}.md"), text));
    }
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let root = home.repo("r", &files);
    home.configure("[mcp]\ntool_timeout_sec = 1", &["r"]);
    // Построение на занятой машине длится сколько угодно, и команда его дожидается.
    assert!(home.run(&["index", &root]).status.success());
    let port = home.start_serve(&[]);
    let client = Client::connect(port);
    wait("индекс готов", || {
        client
            .call("list_files", r#"{"repo":"r"}"#)
            .get("result")
            .map(|_| ())
    });
    let started = std::time::Instant::now();
    let slow = r#"{"repo":"r","regex":"a[ab]{200}[cd]"}"#;
    let text = client.call("grep_text", slow).to_text();
    assert!(text.contains(r#""stop_reason":"cancelled""#), "{text}");
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

/// Восемь опоздавших вызовов дорабатывают, девятый сразу получает отказ, а когда они
/// закончатся, сервер снова отвечает. Вызов git задерживает канал на месте объекта, который назван в `.git/HEAD`.
#[test]
fn the_ninth_late_call_is_refused_until_the_others_finish() {
    let mut home = Home::new("late");
    let root = home.repo("r", &FILES);
    let commit = "a".repeat(40);
    let pipe = format!("{root}/.git/objects/aa/{}", &commit[2..]);
    std::fs::create_dir_all(format!("{root}/.git/objects/aa")).unwrap();
    std::fs::create_dir_all(format!("{root}/.git/refs")).unwrap();
    std::fs::write(format!("{root}/.git/HEAD"), format!("{commit}\n")).unwrap();
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    home.configure("[mcp]\ntool_timeout_sec = 1", &["r"]);
    let file = format!("{}/daemon.toml", home.dir);
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str("git = true\n");
    std::fs::write(&file, text).unwrap();
    let port = home.start_serve(&[]);

    let mut late = Vec::new();
    for _ in 0..8 {
        late.push(std::thread::spawn(move || {
            Client::connect(port).call("git_log", r#"{"repo":"r"}"#)
        }));
    }
    for call in late {
        let text = call.join().unwrap().to_text();
        assert!(text.contains("вызов не уложился в 1 с и прерван"), "{text}");
    }
    let client = Client::connect(port);
    let started = std::time::Instant::now();
    let text = client.call("get_callers", CALLERS).to_text();
    assert!(
        text.contains("сервер ещё выполняет 8 вызовов, прерванных по"),
        "{text}"
    );
    assert!(started.elapsed() < std::time::Duration::from_millis(900));
    // Быстрым инструментам опоздавшие не мешают.
    for (name, arguments) in [
        ("health", "{}"),
        ("stat_file", r#"{"repo":"r","path":"a.py"}"#),
        ("list_files", r#"{"repo":"r"}"#),
    ] {
        let text = client.call(name, arguments).to_text();
        assert!(!text.contains("сервер ещё выполняет"), "{name}: {text}");
    }

    // Каждый вызов ждёт своего открытия канала.
    let release = std::thread::spawn(move || {
        loop {
            drop(std::fs::OpenOptions::new().write(true).open(&pipe));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });
    wait("сервер снова отвечает", || {
        let answer = client.call("get_callers", CALLERS);
        answer.get("result").map(|_| ())
    });
    assert!(!release.is_finished());
}

#[test]
fn a_busy_port_is_an_error() {
    let (home, port) = start("busy", "");
    let number = port.to_string();
    let path = format!("{}/r", home.dir);
    let output = home.run(&[
        "serve",
        "--transport",
        "http",
        "--port",
        &number,
        "--path",
        &path,
    ]);
    assert_eq!(output.status.code(), Some(1));
    let text = common::text(&output.stderr);
    assert!(text.contains(number.as_str()), "{text}");
}
