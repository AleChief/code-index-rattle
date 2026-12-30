//! Сообщения кэшам из `[[cache_targets]]` о том, что файлы изменились.

use crate::log;
use ci_http::{Call, Client, ClientConfig};
use ci_json::Json;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const TIME: Duration = Duration::from_secs(2);

pub struct Targets {
    client: Arc<Client>,
    urls: Vec<String>,
}

fn object(fields: Vec<(&str, Json)>) -> Json {
    let mut out = Vec::new();
    for (name, value) in fields {
        out.push((name.to_string(), value));
    }
    Json::Object(out)
}

impl Targets {
    pub fn new(urls: &[String]) -> Targets {
        let mut kept = Vec::new();
        for url in urls {
            if !url.trim().is_empty() {
                kept.push(url.trim_end_matches('/').to_string());
            }
        }
        let mut config = ClientConfig::new();
        config.time = TIME;
        config.connect_time = TIME;
        Targets {
            client: Arc::new(Client::new(config)),
            urls: kept,
        }
    }

    pub fn urls(&self) -> &[String] {
        self.urls.as_slice()
    }

    /// До обновления: файлы изменились, ответы о них устарели. `files` — путь и mtime.
    pub fn mark_dirty(&self, repo: &str, files: &[(String, i64)]) {
        if self.urls.is_empty() || files.is_empty() {
            return;
        }
        let mut list = Vec::new();
        for (path, mtime) in files {
            list.push(object(vec![
                ("mtime", Json::Int(*mtime)),
                ("path", Json::text(path.as_str())),
            ]));
        }
        let body = object(vec![
            ("files", Json::Array(list)),
            ("repo", Json::text(repo)),
        ]);
        self.post("mark-dirty", vec![body.to_text()]);
    }

    /// После обновления: новые ответы уже можно получить. `is_whole` — забыть и ответы, у которых
    /// нет списка файлов.
    pub fn invalidate(&self, repo: &str, files: &[(String, i64)], is_whole: bool) {
        let mut bodies = Vec::new();
        if !files.is_empty() {
            let mut list = Vec::new();
            for (path, _) in files {
                list.push(Json::text(path.as_str()));
            }
            let body = object(vec![
                ("file_paths", Json::Array(list)),
                ("repo", Json::text(repo)),
            ]);
            bodies.push(body.to_text());
        }
        if is_whole {
            bodies.push(object(vec![("repo", Json::text(repo))]).to_text());
        }
        self.post("invalidate", bodies);
    }

    /// Шлёт всем сразу и ждёт всех: молчащий адрес не должен задерживать остальные.
    fn post(&self, path: &str, bodies: Vec<String>) {
        let mut threads = Vec::new();
        for url in &self.urls {
            for body in &bodies {
                let url = format!("{url}/{path}");
                let body = body.clone();
                let client = Arc::clone(&self.client);
                let work = move || send(&client, url.as_str(), body.as_str());
                match thread::Builder::new().name("cache".to_string()).spawn(work) {
                    Ok(thread) => threads.push(thread),
                    Err(error) => log::warn(format!("[cache_client] поток не запущен: {error}")),
                }
            }
        }
        for thread in threads {
            let _ = thread.join();
        }
    }
}

/// Неудача не мешает работе: у кэша есть срок годности.
fn send(client: &Client, url: &str, body: &str) {
    match client.send(&Call::post_json(url, body)) {
        Ok(answer) if answer.is_success() => {}
        Ok(answer) => log::warn(format!(
            "[cache_client] {url} non-2xx ({}): {}",
            answer.status_text(),
            answer.text()
        )),
        Err(error) => log::warn(format!("[cache_client] {url} send error: {error}")),
    }
}
