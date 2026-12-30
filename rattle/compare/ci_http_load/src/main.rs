use ci_http::*;
use std::sync::Arc;
struct App;
fn handle(_app: &App, request: &Request, exchange: &mut Exchange) -> Result<(), HttpError> {
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/health") => exchange.respond(&Response::json(200, "{\"ok\":true}".to_string())),
        ("POST", "/echo") => { let body = exchange.read_body(4 * 1024 * 1024)?; let mut r = Response::new(200); r.body = body; exchange.respond(&r) }
        ("GET", "/events") => { exchange.start_stream(200, &event_stream_headers())?; for i in 0..100 { exchange.send_event(&Event::new(&format!("{{\"n\":{i}}}")))?; } Ok(()) }
        ("GET", "/stop") => { exchange.respond(&Response::new(204))?; std::process::exit(0) }
        _ => exchange.respond(&Response::text(404, "no such path")),
    }
}
fn main() {
    let port: u16 = std::env::args().nth(1).unwrap().parse().unwrap();
    if std::env::args().nth(2).as_deref() == Some("attack") { return attack(port, std::env::args().nth(3).unwrap().parse().unwrap(), std::env::args().nth(4).unwrap().parse().unwrap()); }
    let mut config = Config::new();
    if std::env::args().nth(2).as_deref() == Some("short") { config.head_time = std::time::Duration::from_secs(2); config.body_time = std::time::Duration::from_secs(2); }
    let server = Server::bind(([127, 0, 0, 1], port).into(), config).unwrap();
    println!("{}", server.address());
    server.run(Arc::new(App), handle);
}

fn attack(port: u16, threads: usize, count: usize) {
    let client = Client::new(ClientConfig { max_idle: threads, ..ClientConfig::new() });
    let begin = std::time::Instant::now(); let failed = std::sync::atomic::AtomicUsize::new(0); let all = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|s| for n in 0..threads { let (client, failed, all) = (&client, &failed, &all); s.spawn(move || { let mut times = Vec::new(); for i in 0..count {
        let t = std::time::Instant::now();
        let ok = if i % 2 == 0 { client.send(&Call::get(&format!("http://127.0.0.1:{port}/health"))).map(|a| a.text() == "{\"ok\":true}") }
            else { let body = format!("{n}-{i}-{}", "z".repeat(i % 5000)); client.send(&Call::post_json(&format!("http://127.0.0.1:{port}/echo"), &body)).map(|a| a.text() == body) };
        times.push(t.elapsed().as_micros() as u64);
        if ok != Ok(true) { if failed.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 3 { println!("{ok:?}") } }
    } all.lock().unwrap().extend(times); }); });
    let t = begin.elapsed().as_secs_f64(); let mut all = all.into_inner().unwrap(); all.sort();
    println!("{threads} потоков: {} запросов, ошибок {}, {:.0} в секунду, медиана {} мкс, 99% {} мкс", threads * count, failed.into_inner(), (threads * count) as f64 / t, all[all.len() / 2], all[all.len() * 99 / 100]);
}
