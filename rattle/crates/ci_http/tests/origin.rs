//! Проверка Host и Origin, разбор Accept. Случаи взяты из тестов rmcp:
//! `transport/streamable_http_server/tower.rs` и `tests/test_custom_headers.rs`.

use ci_http::{
    Event, Headers, OriginRules, Request, accepts, check_foreign, check_origin, check_service,
    has_content_type, http_date, is_quality_acceptable, percent_decode, percent_encode,
    query_pairs, split_unquoted,
};

fn request(headers: &[(&str, &str)]) -> Request {
    let mut list = Headers::new();
    for (name, value) in headers {
        list.push(name, value);
    }
    Request {
        method: "POST".to_string(),
        target: "/mcp".to_string(),
        path: "/mcp".to_string(),
        query: String::new(),
        authority: String::new(),
        headers: list,
        peer: "[::ffff:192.0.2.7]:5".parse().unwrap(),
    }
}

/// Статус отказа или 200.
fn verdict(headers: &[(&str, &str)], hosts: &[&str], origins: &[&str]) -> (u16, String) {
    let mut rules = OriginRules::local();
    if !hosts.is_empty() {
        rules.allowed_hosts.clear();
    }
    for host in hosts {
        rules.allowed_hosts.push(host.to_string());
    }
    for origin in origins {
        rules.allowed_origins.push(origin.to_string());
    }
    match check_origin(&request(headers), &rules) {
        Ok(()) => (200, String::new()),
        Err(response) => (response.status, String::from_utf8(response.body).unwrap()),
    }
}

#[test]
fn checks_hosts() {
    let default = |host: &str| verdict(&[("Host", host)], &[], &[]).0;
    for host in [
        "localhost",
        "localhost:8080",
        "LOCALHOST",
        "127.0.0.1:8011",
        "[::1]:8080",
        "[::1]",
    ] {
        assert_eq!(default(host), 200, "{host}");
    }
    for host in [
        "attacker.example",
        "localhost.attacker.example",
        "127.0.0.2",
        "0.0.0.0",
    ] {
        assert_eq!(default(host), 403, "{host}");
    }
    assert_eq!(
        verdict(&[], &[], &[]),
        (400, "Bad Request: missing Host header".to_string())
    );
    assert_eq!(
        verdict(&[("host", "a b")], &[], &[]),
        (400, "Bad Request: Invalid Host header".to_string())
    );
    assert_eq!(
        verdict(&[("host", "локальный")], &[], &[]),
        (400, "Bad Request: Invalid Host header encoding".to_string()),
    );
    // Порт в списке — только этот порт.
    let hosts = ["example.com:8080"];
    assert_eq!(verdict(&[("host", "example.com:8080")], &hosts, &[]).0, 200);
    assert_eq!(
        verdict(&[("host", "example.com:3000")], &hosts, &[]),
        (403, "Forbidden: Host header is not allowed".to_string()),
    );
    assert_eq!(verdict(&[("host", "example.com")], &hosts, &[]).0, 403);
    // Пустой список разрешает всё, но сам заголовок обязателен и верен.
    let mut rules = OriginRules::local();
    rules.allowed_hosts.clear();
    assert!(check_origin(&request(&[("host", "any.example")]), &rules).is_ok());
    assert_eq!(check_origin(&request(&[]), &rules).unwrap_err().status, 400);
    // Хост может прийти и в адресе запроса.
    let mut absolute = request(&[]);
    absolute.authority = "localhost:80".to_string();
    assert!(check_origin(&absolute, &OriginRules::local()).is_ok());
    absolute.authority = "attacker.example".to_string();
    assert_eq!(
        check_origin(&absolute, &OriginRules::local())
            .unwrap_err()
            .status,
        403
    );
}

#[test]
fn checks_origins() {
    let site = |origin: &str, allowed: &str| {
        verdict(
            &[("Host", "localhost"), ("Origin", origin)],
            &[],
            &[allowed],
        )
        .0
    };
    let allowed = [
        ("http://localhost:8080", "http://localhost:8080"),
        ("https://client.example:8443", "https://client.example:*"),
        ("https://client.example", "https://client.example:*"),
        ("https://client.example:9", "https://client.example"),
        ("https://client.example", "https://client.example:443"),
        ("https://client.example:443", "https://client.example:443"),
        ("http://client.example", "http://client.example:80"),
        ("HTTPS://CLIENT.example", "https://client.EXAMPLE"),
        ("http://[::1]:5000", "http://[::1]:*"),
        ("null", "NULL"),
    ];
    for (origin, entry) in allowed {
        assert_eq!(site(origin, entry), 200, "{origin} {entry}");
    }
    let refused = [
        ("http://attacker.example", "http://localhost:8080"),
        ("http://localhost:3000", "http://localhost:8080"),
        ("http://client.example", "https://client.example"),
        ("https://client.example:8443", "https://client.example:443"),
        ("https://client.example", "https://client.example:8443"),
        ("https://attacker.example:8443", "https://client.example:*"),
        ("http://client.example:8443", "https://client.example:*"),
        ("https://сайт.example", "https://client.example"),
        ("https://client.example", "https://client.example:443:*"),
        ("null", "null:*"),
        ("null", "http://localhost"),
        ("client.example", "client.example"),
        ("", "https://client.example"),
    ];
    for (origin, entry) in refused {
        assert_eq!(site(origin, entry), 403, "{origin} {entry}");
    }
    // Не браузер: заголовка нет.
    assert_eq!(
        verdict(&[("Host", "localhost")], &[], &["http://localhost"]).0,
        200
    );
    // Без списка источников заголовок не проверяется, если это не потребовано.
    let any = request(&[("Host", "localhost"), ("Origin", "http://attacker.example")]);
    let mut rules = OriginRules::local();
    assert!(check_origin(&any, &rules).is_ok());
    rules.checks_empty_origins = true;
    assert_eq!(check_origin(&any, &rules).unwrap_err().status, 403);
}

#[test]
fn explicit_zero_weights_exclude_the_media_range() {
    for quality in ["0", "0.", "0.0", "0.000"] {
        assert!(!is_quality_acceptable(quality), "{quality}");
    }
    for quality in ["0.5", "0.001", "1", "1.", "1.0", "1.000"] {
        assert!(is_quality_acceptable(quality), "{quality}");
    }
    // Неверный вес не учитывается.
    for quality in [
        ".5", "1.001", "1.5", "2", "-0.1", "0.0001", "abc", "", "0.1.2",
    ] {
        assert!(is_quality_acceptable(quality), "{quality}");
    }
}

#[test]
fn split_unquoted_keeps_delimiters_inside_quotes() {
    assert_eq!(
        split_unquoted(r#"a,b"c,d"e;f"#, ','),
        vec!["a", r#"b"c,d"e;f"#]
    );
    assert_eq!(split_unquoted(r#"a;b"c;d"e"#, ';'), vec!["a", r#"b"c;d"e"#]);
    assert_eq!(
        split_unquoted(r#"a;b"c\";d"e"#, ';'),
        vec!["a", r#"b"c\";d"e"#]
    );
    assert_eq!(split_unquoted(r#""a\",b""#, ','), vec![r#""a\",b""#]);
}

#[test]
fn accepted_media_types_drops_only_zero_weighted_entries() {
    let list = request(&[
        (
            "accept",
            r#"text/plain;q=0, application/json;profile="a;q=0", text/event-stream;q=abc"#,
        ),
        ("Accept", "application/xml, */*;q=0.5"),
    ]);
    for media_type in [
        "application/json",
        "text/event-stream",
        "Application/XML",
        "*/*",
    ] {
        assert!(accepts(&list.headers, media_type), "{media_type}");
    }
    for media_type in ["text/plain", "text/html"] {
        assert!(!accepts(&list.headers, media_type), "{media_type}");
    }
    let has_json = |value: &str| {
        has_content_type(
            &request(&[("content-type", value)]).headers,
            "application/json",
        )
    };
    assert!(has_json("Application/JSON ; charset=utf-8"));
    assert!(!has_json("application/jsonp"));
    assert!(!has_json(""));
}

#[test]
fn decodes_queries() {
    let pairs = query_pairs("path=C%3A%2FRepo%201&a=1+2&&b&c=%zz%4&d==%D0%B1");
    let expected = [
        ("path", "C:/Repo 1"),
        ("a", "1 2"),
        ("b", ""),
        ("c", "%zz%4"),
        ("d", "=б"),
    ];
    assert_eq!(pairs.len(), expected.len());
    for (pair, (name, value)) in pairs.iter().zip(expected) {
        assert_eq!((pair.0.as_str(), pair.1.as_str()), (name, value));
    }
    let mut asked = request(&[]);
    asked.query = "path=%2Fa&path=b".to_string();
    assert_eq!(asked.parameter("path").as_deref(), Some("/a"));
    assert_eq!(asked.parameter("none"), None);
    assert_eq!(asked.peer_ip().to_string(), "192.0.2.7");
    // Так кодирует путь клиент демона: `/` и `:` остаются.
    assert_eq!(
        percent_encode("C:/Мой~a b", "/:"),
        "C:/%D0%9C%D0%BE%D0%B9~a%20b"
    );
    assert_eq!(percent_decode("%D0%9C%ff%"), "М\u{fffd}%");
}

#[test]
fn writes_events_and_dates() {
    let mut event = Event::new("");
    event.id = Some("0".to_string());
    event.retry = Some(3000);
    assert_eq!(event.to_text(), "data: \nid: 0\nretry: 3000\n\n");
    event.event = Some("message\ndata: x".to_string());
    event.data = Some("a\r\nb\rc\n".to_string());
    event.id = None;
    event.retry = None;
    assert_eq!(
        event.to_text(),
        "event: message\ndata: a\ndata: b\ndata: c\ndata: \n\n"
    );
    let cases = [
        (0, "Thu, 01 Jan 1970 00:00:00 GMT"),
        (784_111_777, "Sun, 06 Nov 1994 08:49:37 GMT"),
        (951_782_400, "Tue, 29 Feb 2000 00:00:00 GMT"),
        (4_107_542_399, "Sun, 28 Feb 2100 23:59:59 GMT"),
        (4_107_542_400, "Mon, 01 Mar 2100 00:00:00 GMT"),
        (u64::MAX, "Fri, 31 Dec 9999 23:59:59 GMT"),
    ];
    for (seconds, expected) in cases {
        assert_eq!(http_date(seconds), expected);
    }
}

#[test]
fn refuses_pages_of_other_sites() {
    let mut rules = OriginRules::local();
    rules.allowed_hosts.push("code.example".to_string());
    rules
        .allowed_origins
        .push("https://tool.example".to_string());
    let status = |check: fn(&Request, &OriginRules) -> Result<(), ci_http::Response>,
                  headers: &[(&str, &str)]| match check(&request(headers), &rules)
    {
        Ok(()) => 200,
        Err(response) => response.status,
    };
    let both: [fn(&Request, &OriginRules) -> Result<(), ci_http::Response>; 2] =
        [check_foreign, check_service];
    for check in both {
        for origin in [
            "http://localhost:3000",
            "http://127.0.0.1:8011",
            "http://[::1]:8011",
            "https://code.example",
            "https://tool.example",
        ] {
            assert_eq!(
                status(check, &[("Host", "localhost:8011"), ("Origin", origin)]),
                200,
                "{origin}"
            );
        }
        for origin in [
            "https://attacker.example",
            "http://tool.example",
            "http://localhost.attacker.example",
            "http://192.0.2.9",
            "null",
            "мусор",
            "",
        ] {
            assert_eq!(
                status(check, &[("Host", "localhost:8011"), ("Origin", origin)]),
                403,
                "{origin}"
            );
        }
        assert_eq!(status(check, &[("Host", "attacker.example")]), 403);
        // Имя сайта, подменённое на адрес сервера: оба заголовка чужие и совпадают.
        assert_eq!(
            status(
                check,
                &[
                    ("Host", "attacker.example:8011"),
                    ("Origin", "http://attacker.example:8011")
                ]
            ),
            403
        );
    }
    // Узел зовёт узел по адресу, которого в списке имён нет.
    assert_eq!(status(check_service, &[("Host", "192.0.2.7:8011")]), 200);
    assert_eq!(
        status(check_service, &[("Host", "[2001:db8::1]:8011")]),
        200
    );
    assert_eq!(status(check_service, &[]), 200);
    assert_eq!(status(check_foreign, &[("Host", "192.0.2.7:8011")]), 403);
    assert_eq!(status(check_foreign, &[]), 400);
}
