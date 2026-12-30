//! Запросы к языковой модели по протоколу `chat/completions` для команды `enrich`.

use crate::fields::field;
use ci_config::daemon::Enrichment;
use ci_http::{Call, Client, ClientConfig, HttpError};
use ci_json::Json;
use std::time::Duration;

const CONNECT_TIME: Duration = Duration::from_secs(10);
const TIME: Duration = Duration::from_secs(60);
const ATTEMPTS: u32 = 3;
/// Пауза перед второй попыткой, дальше вдвое больше.
const PAUSE: Duration = Duration::from_millis(500);
/// Длиннее тело процедуры модели не отправляется.
const MAX_BODY_CHARS: usize = 16_000;
/// Сколько символов чужого ответа попадает в ошибку.
const SHOWN_CHARS: usize = 500;

pub struct Chat {
    client: Client,
    url: String,
    model: String,
    prompt: String,
    /// Пусто — запросы без авторизации.
    key: String,
}

/// Нужно ли повторить запрос.
enum Failure {
    Final(String),
    Passing(String),
}

/// Подходит ли адрес. Самого адреса в ошибке нет: в нём бывают ключи и пароли.
pub fn check_url(url: &str) -> Result<(), String> {
    let lowered = url.trim().to_lowercase();
    if lowered.starts_with("https://") {
        return Err(
            "В daemon.toml [enrichment].url указан https://, а порт не умеет шифрованных \
             соединений (TLS). Запустите рядом локальный прокси, который принимает http:// на \
             127.0.0.1 и сам обращается к сервису по https, и укажите его адрес: \
             url = \"http://127.0.0.1:ПОРТ/v1/chat/completions\"."
                .to_string(),
        );
    }
    let host = match lowered.strip_prefix("http://") {
        Some(rest) => match rest.find(|c: char| c == '/' || c == '?' || c == '#') {
            Some(at) => &rest[..at],
            None => rest,
        },
        None => "",
    };
    if host.is_empty() || host.contains('@') {
        return Err(
            "В daemon.toml [enrichment].url нужен адрес вида http://ХОСТ:ПОРТ/ПУТЬ, без имени и \
             пароля."
                .to_string(),
        );
    }
    Ok(())
}

impl Chat {
    /// Ключ берётся из переменной окружения `api_key_env`, как у оригинала.
    pub fn new(settings: &Enrichment) -> Result<Chat, String> {
        let key = match &settings.api_key_env {
            Some(name) => match std::env::var(name.as_str()) {
                Ok(key) => key,
                Err(_) => return Err(format!("env-переменная {name} не задана (api_key_env)")),
            },
            None => String::new(),
        };
        let mut config = ClientConfig::new();
        config.connect_time = CONNECT_TIME;
        config.time = TIME;
        Ok(Chat {
            client: Client::new(config),
            url: settings.url.trim().to_string(),
            model: settings.model.clone(),
            prompt: settings.prompt_template.clone(),
            key,
        })
    }

    /// Слова для поиска процедуры; `None` — модель ничего не предложила.
    pub fn words(&self, name: &str, body: &str) -> Result<Option<String>, String> {
        let answer = self.ask(question(name, body).as_str())?;
        Ok(read_words(answer.as_str()))
    }

    fn ask(&self, question: &str) -> Result<String, String> {
        let request = self.request(question);
        let mut pause = PAUSE;
        let mut attempt = 1;
        loop {
            match self.send(request.as_str()) {
                Ok(text) => return Ok(text),
                Err(Failure::Final(message)) => return Err(message),
                Err(Failure::Passing(message)) if attempt == ATTEMPTS => return Err(message),
                Err(Failure::Passing(_)) => {}
            }
            std::thread::sleep(pause);
            pause = pause.saturating_mul(2);
            attempt += 1;
        }
    }

    fn request(&self, question: &str) -> String {
        let message = |role: &str, content: &str| {
            Json::Object(vec![
                field("role", Json::text(role)),
                field("content", Json::text(content)),
            ])
        };
        let messages = vec![
            message("system", self.prompt.as_str()),
            message("user", question),
        ];
        Json::Object(vec![
            field("model", Json::text(self.model.as_str())),
            field("messages", Json::Array(messages)),
            field("temperature", Json::Float(0.2)),
        ])
        .to_text()
    }

    fn send(&self, request: &str) -> Result<String, Failure> {
        let mut call = Call::post_json(self.url.as_str(), request);
        if !self.key.is_empty() {
            let value = format!("Bearer {}", self.key);
            call.headers.push("authorization", value.as_str());
        }
        let answer = match self.client.send(&call) {
            Ok(answer) => answer,
            // Текст этой ошибки содержит адрес.
            Err(HttpError::Usage(_)) => {
                return Err(Failure::Final(
                    "адрес из [enrichment].url или ключ нельзя отправить по HTTP".to_string(),
                ));
            }
            Err(error) => {
                return Err(Failure::Passing(format!("send chat-completions: {error}")));
            }
        };
        if answer.is_success() {
            return match read_answer(answer.body.as_slice()) {
                Ok(content) => Ok(content),
                Err(message) => Err(Failure::Final(message)),
            };
        }
        let text = answer.text();
        let shown = first_chars(self.hidden(text.as_str()).as_str(), SHOWN_CHARS).to_string();
        let status = answer.status_text();
        // Повтор придёт на тот же адрес. Новый не печатается: в адресах бывают ключи.
        if answer.status >= 300 && answer.status < 400 {
            return Err(Failure::Final(format!(
                "chat-completions {status}: сервис перенаправляет запрос, а порт за ним не идёт; \
                 укажите в [enrichment].url конечный адрес"
            )));
        }
        // 4xx — неверный ключ или имя модели: повтор не поможет.
        if answer.status >= 400 && answer.status < 500 {
            return Err(Failure::Final(format!(
                "chat-completions {status} (без retry): {shown}"
            )));
        }
        Err(Failure::Passing(format!(
            "chat-completions {status}: {shown}"
        )))
    }

    /// Сервис бывает повторяет ключ в тексте ошибки.
    fn hidden(&self, text: &str) -> String {
        if self.key.is_empty() {
            text.to_string()
        } else {
            text.replace(self.key.as_str(), "***")
        }
    }
}

pub fn read_answer(body: &[u8]) -> Result<String, String> {
    let unreadable = |reason: &str| {
        Err(format!(
            "не удалось распарсить chat-completions ответ: {reason}"
        ))
    };
    // Знаки замены вместо испорченных букв попали бы в слова для поиска.
    let Ok(text) = std::str::from_utf8(body) else {
        return unreadable("он не в UTF-8");
    };
    let answer = match Json::parse(text) {
        Ok(answer) => answer,
        Err(error) => return unreadable(error.describe(text).as_str()),
    };
    let Some(choices) = answer.get("choices").and_then(Json::as_array) else {
        return unreadable("нет choices");
    };
    let content = match choices.first().and_then(|choice| choice.get("message")) {
        Some(message) => message.get("content").and_then(Json::as_str),
        None => None,
    };
    match content {
        Some(content) => Ok(content.to_string()),
        None => Err("chat-completions ответ без choices[0].message.content".to_string()),
    }
}

/// Первые `count` символов.
fn first_chars(text: &str, count: usize) -> &str {
    match text.char_indices().nth(count) {
        Some((at, _)) => &text[..at],
        None => text,
    }
}

fn question(name: &str, body: &str) -> String {
    let kept = first_chars(body, MAX_BODY_CHARS);
    let tail = if kept.len() < body.len() {
        "\n…(обрезано)…"
    } else {
        ""
    };
    format!("Процедура `{name}`:\n\n{kept}{tail}")
}

/// Ответ модели одной строкой: слова через запятую, без номеров и маркеров списка.
pub fn read_words(answer: &str) -> Option<String> {
    let mut joined = String::new();
    for line in answer.lines() {
        let item = without_marker(line.trim());
        if item.is_empty() {
            continue;
        }
        if !joined.is_empty() {
            joined.push_str(", ");
        }
        joined.push_str(item);
    }
    let mut out = String::with_capacity(joined.len());
    let mut after_comma = false;
    let mut after_space = false;
    for c in joined.chars() {
        if c == ',' {
            if after_comma {
                continue;
            }
            if out.ends_with(' ') {
                out.pop();
            }
            out.push_str(", ");
            after_comma = true;
            after_space = true;
        } else if c.is_whitespace() {
            if !after_space {
                out.push(' ');
                after_space = true;
            }
        } else {
            out.push(c);
            after_comma = false;
            after_space = false;
        }
    }
    let words = out.trim_matches(|c: char| c.is_whitespace() || c == ',');
    if words.is_empty() {
        None
    } else {
        Some(words.to_string())
    }
}

/// Строка без `-`, `*`, `•`, `12.`, `12)` или `12:` в начале.
fn without_marker(line: &str) -> &str {
    for marker in ['-', '*', '•'] {
        if let Some(rest) = line.strip_prefix(marker) {
            return rest.trim();
        }
    }
    let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
    if rest.len() < line.len() {
        for marker in ['.', ')', ':'] {
            if let Some(rest) = rest.strip_prefix(marker) {
                return rest.trim();
            }
        }
    }
    line
}
