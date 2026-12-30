//! События `text/event-stream`.

use crate::headers::Headers;

/// Комментарий, который держит соединение живым: оригинал шлёт его каждые 15 секунд.
pub const PING: &str = ":\n\n";

/// Одно событие. Отсутствующие поля не пишутся.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub event: Option<String>,
    pub data: Option<String>,
    pub id: Option<String>,
    /// Через сколько миллисекунд клиенту переподключаться.
    pub retry: Option<u64>,
}

impl Event {
    pub fn new(data: &str) -> Event {
        Event {
            event: None,
            data: Some(data.to_string()),
            id: None,
            retry: None,
        }
    }

    /// Запись события. Порядок полей тот же, что у `sse-stream`.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        if let Some(event) = &self.event {
            push_field(&mut out, "event: ", first_line(event.as_str()));
        }
        if let Some(data) = &self.data {
            // Перевод строки внутри данных закончил бы поле.
            for line in data.replace("\r\n", "\n").replace("\r", "\n").split('\n') {
                push_field(&mut out, "data: ", line);
            }
        }
        if let Some(id) = &self.id {
            push_field(&mut out, "id: ", first_line(id.as_str()));
        }
        if let Some(retry) = self.retry {
            push_field(&mut out, "retry: ", retry.to_string().as_str());
        }
        out.push('\n');
        out
    }
}

fn push_field(out: &mut String, name: &str, value: &str) {
    out.push_str(name);
    out.push_str(value);
    out.push('\n');
}

/// Имя события и номер — одна строка: остаток дал бы клиенту лишние поля.
fn first_line(text: &str) -> &str {
    let bytes = text.as_bytes();
    let mut end = 0;
    while end < bytes.len() && bytes[end] != b'\n' && bytes[end] != b'\r' {
        end += 1;
    }
    &text[..end]
}

/// Заголовки потока событий, как у rmcp.
pub fn event_stream_headers() -> Headers {
    let mut headers = Headers::new();
    headers.push("content-type", "text/event-stream");
    headers.push("cache-control", "no-cache");
    headers.push("x-accel-buffering", "no");
    headers
}
