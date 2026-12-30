//! Клиент демона: команды `daemon` и `serve`, который спрашивает о своих папках.

use crate::ipc::{Health, PathInfo, RuntimeInfo};
use crate::lock;
use ci_config::home;
use ci_http::{Answer, Call, Client, ClientConfig, HttpError, percent_encode};
use ci_json::Json;
use std::time::{Duration, Instant};

const TIME: Duration = Duration::from_secs(3);
/// Срок `reload` и `stop`: демон ждёт поток папки, которую убрали и сразу вернули, и за три
/// секунды справляется не всегда. Команда отвечала отказом, хотя демон её выполнял.
const COMMAND_TIME: Duration = Duration::from_secs(30);
const RETRY_PAUSE: Duration = Duration::from_millis(50);

pub struct DaemonClient {
    client: Client,
}

/// Почему демон не ответил о папке.
#[derive(Debug, Clone, PartialEq)]
pub enum Trouble {
    /// Демона нет: `daemon.json` не найден или соединение не принято.
    Offline(String),
    /// Демон есть, но ответ не получен.
    Failed(String),
}

impl Trouble {
    pub fn message(&self) -> &str {
        match self {
            Trouble::Offline(message) | Trouble::Failed(message) => message.as_str(),
        }
    }
}

/// Чего не хватает, чтобы найти демона.
pub fn unavailable_hint() -> String {
    match home::runtime_file() {
        Ok(path) => format!(
            "Демон не найден: отсутствует runtime-info файл {path}. CODE_INDEX_HOME = {}. Проверьте: (1) демон запущен — `code-index daemon run`; (2) демон и этот процесс используют ОДИН CODE_INDEX_HOME. Частая причина: GUI-клиент (VS Code/Continue/Cline) на Linux/macOS не читает ~/.bashrc, поэтому serve не видит CODE_INDEX_HOME из шелла — задайте его тем же абсолютным путём, что у демона, в секции \"env\" MCP-конфигурации клиента.",
            home::directory().unwrap_or_default()
        ),
        Err(_) => "Демон не найден: переменная окружения CODE_INDEX_HOME не задана для этого процесса. Задайте её тем же абсолютным путём, что у демона. Для GUI-клиентов (VS Code/Continue/Cline) на Linux/macOS — в секции \"env\" MCP-конфигурации, т.к. ~/.bashrc к ним не применяется. Пример: \"env\": { \"CODE_INDEX_HOME\": \"/home/you/code-index\" }.".to_string(),
    }
}

/// `daemon.json`; `None` — демон не запускался или завершился сам.
pub fn runtime_info() -> Option<RuntimeInfo> {
    let path = home::runtime_file().ok()?;
    let text = std::fs::read_to_string(path).ok()?;
    RuntimeInfo::read(text.as_str()).ok()
}

/// Завершился ли демон, не убрав за собой `daemon.json`.
fn is_gone() -> bool {
    match home::pid_file() {
        Ok(file) => lock::is_abandoned(file.as_str()),
        Err(_) => false,
    }
}

fn is_refused(error: &HttpError) -> bool {
    match error {
        HttpError::Connect(_) => true,
        _ => false,
    }
}

impl Default for DaemonClient {
    fn default() -> DaemonClient {
        DaemonClient::new()
    }
}

impl DaemonClient {
    pub fn new() -> DaemonClient {
        let mut config = ClientConfig::new();
        config.time = TIME;
        config.connect_time = TIME;
        DaemonClient {
            client: Client::new(config),
        }
    }

    fn command(&self, method: &str, path: &str, time: Duration) -> Result<String, String> {
        let Some(info) = runtime_info() else {
            return Err(unavailable_hint());
        };
        let url = format!("{}{path}", info.base_url());
        let mut call = Call::get(url.as_str());
        call.method = method.to_string();
        call.time = Some(time);
        match self.client.send(&call) {
            Ok(answer) => body(answer),
            Err(error) => Err(format!("{method} {url} → {error}")),
        }
    }

    pub fn health(&self) -> Result<Health, String> {
        Health::read(self.command("GET", "/health", TIME)?.as_str())
    }

    /// Просит перечитать настройки. Возвращает ответ демона как есть.
    pub fn reload(&self) -> Result<Json, String> {
        read(self.command("POST", "/reload", COMMAND_TIME)?.as_str())
    }

    pub fn stop(&self) -> Result<Json, String> {
        read(self.command("POST", "/stop", COMMAND_TIME)?.as_str())
    }

    /// Состояние папки. Оборванный запрос повторяется один раз в пределах общего срока. `waited` -
    /// сколько уже ждёт тот, для кого спрашивают: ему годится сверка, которая началась после его
    /// вызова.
    pub fn path_status(&self, root: &str, waited: Duration) -> Result<PathInfo, Trouble> {
        let Some(info) = runtime_info() else {
            return Err(offline(unavailable_hint().as_str()));
        };
        let url = format!(
            "{}/path-status?path={}&waited_ms={}",
            info.base_url(),
            percent_encode(root, "-_.~/:"),
            waited.as_millis()
        );
        match self.ask_status(url.as_str()) {
            // Порт убитого демона система отдаёт другим программам. Повтор запроса к чужой ничего
            // не изменит: демона нет.
            Err(Trouble::Failed(_)) if is_gone() => Err(offline(
                format!(
                    "процесс {} завершился, порт {} занят другой программой",
                    info.pid, info.http_port
                )
                .as_str(),
            )),
            answer => answer,
        }
    }

    pub fn ask_status(&self, url: &str) -> Result<PathInfo, Trouble> {
        let started = Instant::now();
        let mut call = Call::get(url);
        let answer = match self.client.send(&call) {
            Err(error) if !is_timeout(&error) => {
                std::thread::sleep(RETRY_PAUSE);
                let left = TIME.saturating_sub(started.elapsed());
                if left.is_zero() {
                    return Err(trouble(&error));
                }
                call.time = Some(left);
                match self.client.send(&call) {
                    Ok(answer) => answer,
                    Err(repeated) if is_timeout(&repeated) => return Err(trouble(&error)),
                    Err(repeated) => return Err(trouble(&repeated)),
                }
            }
            Err(error) => return Err(trouble(&error)),
            Ok(answer) => answer,
        };
        let text = match body(answer) {
            Ok(text) => text,
            Err(message) => return Err(failed(message.as_str())),
        };
        match PathInfo::read(text.as_str()) {
            Ok(info) => Ok(info),
            Err(message) => Err(failed(message.as_str())),
        }
    }
}

fn is_timeout(error: &HttpError) -> bool {
    match error {
        HttpError::Timeout => true,
        _ => false,
    }
}

fn offline(reason: &str) -> Trouble {
    Trouble::Offline(format!(
        "Демон code-index недоступен ({reason}). Проверьте запуск демона и CODE_INDEX_HOME."
    ))
}

fn failed(reason: &str) -> Trouble {
    Trouble::Failed(format!(
        "Не удалось получить статус пути от демона ({reason}). Повторите запрос."
    ))
}

fn trouble(error: &HttpError) -> Trouble {
    let reason = error.to_string();
    if is_refused(error) {
        offline(reason.as_str())
    } else {
        failed(reason.as_str())
    }
}

fn body(answer: Answer) -> Result<String, String> {
    if answer.is_success() {
        Ok(answer.text())
    } else {
        Err(format!("HTTP {}", answer.status_text()))
    }
}

fn read(text: &str) -> Result<Json, String> {
    match Json::parse(text) {
        Ok(json) => Ok(json),
        Err(error) => Err(error.describe(text)),
    }
}
