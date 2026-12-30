#![allow(dead_code)]
#[path = "../../../crates/ci_http/src/error.rs"] mod error;
#[path = "../../../crates/ci_http/src/headers.rs"] mod headers;
#[path = "../../../crates/ci_http/src/uri.rs"] mod uri;
#[path = "../../../crates/ci_http/src/head.rs"] mod head;
mod rmcp;
use std::collections::BTreeMap;

struct Rng(u64);
impl Rng { fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 }
 fn below(&mut self, n: usize) -> usize { (self.next() >> 11) as usize % n.max(1) }
 fn pick<'a>(&mut self, l: &[&'a str]) -> &'a str { l[self.below(l.len())] } }

const BITS: &[&str] = &["http://", "https://", "HTTP://", "HttpS://", "ftp://", "://", "a+b.c-d~://", "localhost", "LOCALHOST", "127.0.0.1", "[::1]", "::1", "[::ffff:127.0.0.1]", "client.example", ":80", ":443", ":8080", ":+80", ":", ":99999", ":*", "/", "/path", "?a=b", "#f", "@", "user:pw@", "%41", "%", " ", "\t", "null", "NULL", "*", "é", "\u{1}", "[", "]", "\"", "{", "}", "<", ">", "\\", "^", "`", "|", ",", ";", "a", "."];
fn word(rng: &mut Rng) -> String { let mut s = String::new(); for _ in 0..rng.below(6) { s.push_str(rng.pick(BITS)); } s }

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let n: usize = a[2].parse().unwrap(); let mut rng = Rng(a[3].parse::<u64>().unwrap() | 1); for _ in 0..10 { rng.next(); }
    match a[1].as_str() { "uri" => uris(n, &mut rng), "origin" => origins(n, &mut rng), "accept" => accepts(n, &mut rng), "head" => heads(n, &mut rng), _ => panic!() }
}
fn uris(n: usize, rng: &mut Rng) {
    let (mut same, mut ok, mut shown, mut same_a, mut ok_a) = (0, 0, 0, 0, 0);
    for _ in 0..n {
        let t = word(rng);
        let ours = uri::parse_uri(&t).map(|u| (u.scheme, u.authority, u.path, u.query));
        let theirs = http::Uri::try_from(t.as_str()).ok().map(|u| (u.scheme_str().unwrap_or("").to_string(), u.authority().map_or("", |a| a.as_str()).to_string(), u.path().to_string(), u.query().unwrap_or("").to_string()));
        if ours.is_some() { ok += 1 }
        if ours == theirs { same += 1 } else if shown < 8 { shown += 1; println!("URI {t:?}\n  {ours:?}\n  {theirs:?}") }
        let ours = uri::parse_authority(&t).map(|a| (a.host, a.port));
        let theirs = http::uri::Authority::try_from(t.as_str()).ok().map(|a| (a.host().to_string(), a.port_u16()));
        if ours.is_some() { ok_a += 1 }
        if ours == theirs { same_a += 1 } else if shown < 8 { shown += 1; println!("AUTH {t:?}\n  {ours:?}\n  {theirs:?}") }
    }
    println!("Uri: {same}/{n} (верных {ok}); Authority: {same_a}/{n} (верных {ok_a})");
}
fn origins(n: usize, rng: &mut Rng) {
    let hosts = ["localhost", "127.0.0.1", "::1", "[::1]", "example.com:8080", "Example.com", "", " localhost ", "a:b", "*"];
    let origins = ["null", "https://client.example", "http://client.example:*", "https://client.example:443", "https://client.example:8443", "http://[::1]:*", "http://localhost:80", "null:*", "https://x:443:*", "", "ftp://client.example", "junk"];
    let simple = ["localhost", "localhost:80", "127.0.0.1:8011", "[::1]:5", "[::1]", "EXAMPLE.com", "example.com:8080", "example.com:81", "evil.com", ""];
    let osimple = ["null", "https://client.example", "https://client.example:443", "https://client.example:8443", "http://client.example", "http://CLIENT.example:9", "http://[::1]:5", "http://localhost", "HTTPS://client.example/", "https://evil"];
    let mut stat: BTreeMap<String, usize> = BTreeMap::new(); let (mut same, mut shown) = (0, 0);
    for _ in 0..n {
        let mut rules = ci_http::OriginRules { allowed_hosts: vec![], allowed_origins: vec![], checks_empty_origins: rng.below(4) == 0 };
        for _ in 0..rng.below(4) { rules.allowed_hosts.push(if rng.below(6) == 0 { word(rng) } else { rng.pick(&hosts).to_string() }) }
        for _ in 0..rng.below(4) { rules.allowed_origins.push(if rng.below(6) == 0 { word(rng) } else { rng.pick(&origins).to_string() }) }
        let mut ours = ci_http::Headers::new(); let mut theirs = http::HeaderMap::new();
        let mut add = |name: &'static str, v: String| { let v = v.trim_matches(|c| c == ' ' || c == '\t').to_string(); if let Ok(x) = http::HeaderValue::from_bytes(v.as_bytes()) { theirs.append(name, x); ours.push(name, &v); } };
        if rng.below(12) > 0 { let v = if rng.below(4) == 0 { word(rng) } else { rng.pick(&simple).to_string() }; add("host", v) }
        if rng.below(4) > 0 { let v = if rng.below(4) == 0 { word(rng) } else { rng.pick(&osimple).to_string() }; add("origin", v) }
        let target = if rng.below(3) == 0 { "http://localhost:1/mcp" } else { "/mcp" };
        let u: http::Uri = target.parse().unwrap(); let mine = uri::parse_uri(target).unwrap();
        let request = ci_http::Request { method: "GET".into(), target: target.into(), path: mine.path, query: mine.query, authority: mine.authority, headers: ours, peer: "127.0.0.1:1".parse().unwrap() };
        let a = match ci_http::check_origin(&request, &rules) { Ok(()) => (200, String::new()), Err(r) => (r.status, String::from_utf8(r.body).unwrap()) };
        let config = rmcp::StreamableHttpServerConfig { allowed_hosts: rules.allowed_hosts.clone(), allowed_origins: rules.allowed_origins.clone(), validate_empty_origin_allowlist: rules.checks_empty_origins };
        let b = match rmcp::validate_dns_rebinding_headers(&u, &theirs, &config) { Ok(()) => (200, String::new()), Err((s, t)) => (s, t.to_string()) };
        *stat.entry(format!("{} {}", b.0, b.1)).or_default() += 1;
        if a == b { same += 1 } else if shown < 8 { shown += 1; println!("{request:?}\n{rules:?}\n  {a:?}\n  {b:?}") }
    }
    println!("Host/Origin: {same}/{n}\n{stat:#?}");
}
fn accepts(n: usize, rng: &mut Rng) {
    let bits = ["application/json", "text/event-stream", "Text/Event-Stream", "*/*", ",", ",", ";", "q=0", "q=0.0", "q=0.000", "q=0.0000", "Q = 0.", "q=.5", "q=1", "q=0.x", " ", "\"", "\\", "\"a;q=0\"", "a=b", "q", "é"];
    let (mut same, mut yes) = (0, 0);
    for _ in 0..n {
        let mut ours = ci_http::Headers::new(); let mut theirs = http::HeaderMap::new();
        for _ in 0..1 + rng.below(2) { let mut s = String::new(); for _ in 0..rng.below(9) { s.push_str(rng.pick(&bits)) } let s = s.trim().to_string();
            theirs.append("accept", http::HeaderValue::from_bytes(s.as_bytes()).unwrap()); ours.push("Accept", &s); }
        let mut ok = true;
        for t in ["application/json", "text/event-stream"] {
            let a = ci_http::accepts(&ours, t); let b = rmcp::accepted_media_types(&theirs).any(|e| e.eq_ignore_ascii_case(t));
            if a { yes += 1 } if a != b { ok = false; println!("{ours:?} {t} {a} {b}") }
        }
        if ok { same += 1 }
    }
    println!("Accept: {same}/{n}, допущено {yes}");
}
fn heads(n: usize, rng: &mut Rng) {
    let seeds = ["GET / HTTP/1.1\r\nHost: a\r\n\r\n", "POST /federate/x?a=b%20c HTTP/1.1\r\nHost: a:80\r\nContent-Length: 5\r\nAccept: */*\r\n\r\n", "POST http://h/p HTTP/1.0\r\nTransfer-Encoding: chunked\r\nX: \tv v \r\nY:\r\n\r\n"];
    let bits = ["\r\n", "\n", "\r", " ", "\t", ":", "\0", "\u{7f}", "é", "Content-Length: 5\r\n", "Content-Length: +5\r\n", "Transfer-Encoding: chunked\r\n", "Transfer-Encoding : chunked\r\n", " folded\r\n", "HTTP/1.1", "HTTP/1.2", "HTTP/2.0", "GET", "/", "?", "#", "%", "\"", "(", "A: b\r\n", "\r\n\r\n", "[", "\\"];
    let mut stat: BTreeMap<String, usize> = BTreeMap::new(); let (mut both, mut bad) = (0, 0);
    for _ in 0..n {
        let mut t = rng.pick(&seeds).as_bytes().to_vec();
        for _ in 0..rng.below(4) {
            let p = rng.below(t.len() + 1);
            match rng.below(5) { 0 if p < t.len() => { t.remove(p); } 1 if p < t.len() => { t[p] = (rng.next() >> 20) as u8; } _ => { let b = rng.pick(&bits).as_bytes().to_vec(); t.splice(p..p, b); } }
        }
        let Some(end) = head::find_end(&t, 0) else { continue }; t.truncate(end);
        if t.starts_with(b"\r\n") { continue }
        let ours = head::parse_request(&t);
        if ours.is_err() && ours.as_ref().err().unwrap().text == "invalid request target" { let l = t.split(|b| *b == b' ').nth(1).unwrap(); if http::Uri::try_from(l).map_or(false, |u| u.path_and_query().is_some()) && l != b"" && std::str::from_utf8(l).is_ok() { *stat.entry("  из них адрес принимает http::Uri".into()).or_default() += 1; } }
        let mut hs = [httparse::EMPTY_HEADER; 128]; let mut r = httparse::Request::new(&mut hs);
        let theirs = r.parse(&t);
        let theirs_ok = matches!(theirs, Ok(httparse::Status::Complete(_)));
        match ours {
            Ok(h) => {
                let u = http::Uri::try_from(r.path.unwrap_or("").as_bytes());
                let same = theirs_ok && theirs == Ok(httparse::Status::Complete(t.len())) && r.method == Some(&h.method) && r.path == Some(&h.target) && r.version == Some(h.minor)
                    && u.as_ref().map_or(false, |u| u.path() == h.uri.path && u.query().unwrap_or("") == h.uri.query)
                    && r.headers.len() == h.headers.list.len() && r.headers.iter().zip(&h.headers.list).all(|(a, b)| a.name == b.0 && String::from_utf8_lossy(a.value) == b.1);
                if same { both += 1 } else { bad += 1; if bad < 10 { println!("РАСХОЖДЕНИЕ {:?}\n  {:?} {theirs:?} {:?}", String::from_utf8_lossy(&t), h.headers, r) } }
            }
            Err(e) => *stat.entry(format!("{} {}{}", e.status, e.text, if theirs_ok { " (httparse принимает)" } else { "" })).or_default() += 1,
        }
    }
    println!("приняты и прочитаны одинаково: {both}, расхождений: {bad}\n{stat:#?}");
}
