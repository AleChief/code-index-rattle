//! Сообщения между демоном и его клиентами: `serve` и командами `daemon`.
//! Поля и их порядок — как у оригинала.

use ci_json::Json;

/// Содержимое `daemon.json`: по нему демон находят клиенты.
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeInfo {
    pub pid: u32,
    pub version: String,
    pub http_host: String,
    pub http_port: u16,
    pub started_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathStatus {
    NotStarted,
    InitialIndexing,
    Ready,
    ReindexingBatch,
    /// Индекс уже обновлён, досчитываются данные языка (1С).
    ReindexingExtras,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Progress {
    pub files_done: usize,
    pub files_total: usize,
}

/// Непрочитанные файлы папки: в индексе их прежняя версия или их там нет вовсе.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UnreadFiles {
    /// Сколько их всего.
    pub count: usize,
    /// Первые по алфавиту пути от корня папки.
    pub paths: Vec<String>,
}

/// Состояние папки. Служит и ответом `/path-status`, и строкой `/health`.
#[derive(Debug, Clone, PartialEq)]
pub struct PathInfo {
    pub path: String,
    pub status: PathStatus,
    pub progress: Option<Progress>,
    pub error: Option<String>,
    /// Есть только в `/health`.
    pub last_ready_at: Option<String>,
    /// От состояния не зависят: папка бывает готова и с непрочитанными файлами.
    pub unread_files: Option<UnreadFiles>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Health {
    pub status: String,
    pub version: String,
    pub pid: u32,
    pub uptime_sec: u64,
    pub started_at: String,
    pub paths: Vec<PathInfo>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReloadReport {
    pub reloaded: bool,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub unchanged: Vec<String>,
    /// Из `unchanged` те, чьи настройки проекта изменились и уже применяются.
    pub restarted: Vec<String>,
    /// Что нужно перезапустить руками, чтобы правка подействовала.
    pub restart_required: Vec<String>,
    pub error: Option<String>,
}

fn field(name: &str, value: Json) -> (String, Json) {
    (name.to_string(), value)
}

fn texts(list: &[String]) -> Json {
    let mut items = Vec::new();
    for text in list {
        items.push(Json::text(text.as_str()));
    }
    Json::Array(items)
}

fn text_of(json: &Json, name: &str) -> Result<String, String> {
    match json.get(name).and_then(Json::as_str) {
        Some(text) => Ok(text.to_string()),
        None => Err(format!("нет строки `{name}`")),
    }
}

fn optional_text(json: &Json, name: &str) -> Option<String> {
    match json.get(name).and_then(Json::as_str) {
        Some(text) => Some(text.to_string()),
        None => None,
    }
}

fn number_of(json: &Json, name: &str) -> Result<u64, String> {
    if let Some(number) = json.get(name).and_then(Json::as_i64) {
        if let Ok(number) = u64::try_from(number) {
            return Ok(number);
        }
    }
    Err(format!("нет числа `{name}`"))
}

fn small_of(json: &Json, name: &str) -> Result<u32, String> {
    match u32::try_from(number_of(json, name)?) {
        Ok(number) => Ok(number),
        Err(_) => Err(format!("число `{name}` слишком велико")),
    }
}

fn parse(text: &str) -> Result<Json, String> {
    match Json::parse(text) {
        Ok(json) => Ok(json),
        Err(error) => Err(error.describe(text)),
    }
}

impl RuntimeInfo {
    pub fn to_json(&self) -> Json {
        Json::Object(vec![
            field("pid", Json::Int(self.pid as i64)),
            field("version", Json::text(self.version.as_str())),
            field("http_host", Json::text(self.http_host.as_str())),
            field("http_port", Json::Int(self.http_port as i64)),
            field("started_at", Json::text(self.started_at.as_str())),
        ])
    }

    pub fn read(text: &str) -> Result<RuntimeInfo, String> {
        let json = parse(text)?;
        Ok(RuntimeInfo {
            pid: small_of(&json, "pid")?,
            version: text_of(&json, "version")?,
            http_host: text_of(&json, "http_host")?,
            http_port: match u16::try_from(number_of(&json, "http_port")?) {
                Ok(port) => port,
                Err(_) => return Err("число `http_port` слишком велико".to_string()),
            },
            started_at: text_of(&json, "started_at")?,
        })
    }

    pub fn base_url(&self) -> String {
        if self.http_host.contains(':') {
            format!("http://[{}]:{}", self.http_host, self.http_port)
        } else {
            format!("http://{}:{}", self.http_host, self.http_port)
        }
    }
}

const NAMES: [(PathStatus, &str); 6] = [
    (PathStatus::NotStarted, "not_started"),
    (PathStatus::InitialIndexing, "initial_indexing"),
    (PathStatus::Ready, "ready"),
    (PathStatus::ReindexingBatch, "reindexing_batch"),
    (PathStatus::ReindexingExtras, "reindexing_extras"),
    (PathStatus::Error, "error"),
];

impl PathStatus {
    pub fn as_str(self) -> &'static str {
        for (status, name) in NAMES {
            if status == self {
                return name;
            }
        }
        "error"
    }

    pub fn read(text: &str) -> Result<PathStatus, String> {
        for (status, name) in NAMES {
            if name == text {
                return Ok(status);
            }
        }
        Err(format!("неизвестное состояние `{text}`"))
    }
}

impl Progress {
    /// Проценты с одним знаком; `None`, если файлов нет.
    pub fn percent(&self) -> Option<f64> {
        if self.files_total == 0 {
            return None;
        }
        let share = self.files_done as f32 / self.files_total as f32;
        // Точность как у `f32` оригинала, но без его хвоста при печати через `f64`.
        let tenths = (share * 100.0 * 10.0).round();
        Some(tenths as f64 / 10.0)
    }

    pub fn to_json(&self) -> Json {
        let mut fields = vec![
            field("files_done", Json::Int(self.files_done as i64)),
            field("files_total", Json::Int(self.files_total as i64)),
        ];
        if let Some(percent) = self.percent() {
            fields.push(field("percent", Json::Float(percent)));
        }
        Json::Object(fields)
    }

    fn read(json: &Json) -> Result<Progress, String> {
        Ok(Progress {
            files_done: number_of(json, "files_done")? as usize,
            files_total: number_of(json, "files_total")? as usize,
        })
    }
}

impl UnreadFiles {
    fn to_json(&self) -> Json {
        Json::Object(vec![
            field("count", Json::Int(self.count as i64)),
            field("paths", texts(self.paths.as_slice())),
        ])
    }

    fn read(json: &Json) -> Result<UnreadFiles, String> {
        let mut paths = Vec::new();
        if let Some(items) = json.get("paths").and_then(Json::as_array) {
            for item in items {
                if let Some(path) = item.as_str() {
                    paths.push(path.to_string());
                }
            }
        }
        Ok(UnreadFiles {
            count: number_of(json, "count")? as usize,
            paths,
        })
    }
}

impl PathInfo {
    pub fn to_json(&self) -> Json {
        let mut fields = vec![
            field("path", Json::text(self.path.as_str())),
            field("status", Json::text(self.status.as_str())),
        ];
        if let Some(progress) = &self.progress {
            fields.push(field("progress", progress.to_json()));
        }
        if let Some(error) = &self.error {
            fields.push(field("error", Json::text(error.as_str())));
        }
        if let Some(time) = &self.last_ready_at {
            fields.push(field("last_ready_at", Json::text(time.as_str())));
        }
        if let Some(unread) = &self.unread_files {
            fields.push(field("unread_files", unread.to_json()));
        }
        Json::Object(fields)
    }

    fn from_json(json: &Json) -> Result<PathInfo, String> {
        Ok(PathInfo {
            path: text_of(json, "path")?,
            status: PathStatus::read(text_of(json, "status")?.as_str())?,
            progress: match json.get("progress") {
                Some(progress) if !progress.is_null() => Some(Progress::read(progress)?),
                _ => None,
            },
            error: optional_text(json, "error"),
            last_ready_at: optional_text(json, "last_ready_at"),
            unread_files: match json.get("unread_files") {
                Some(unread) if !unread.is_null() => Some(UnreadFiles::read(unread)?),
                _ => None,
            },
        })
    }

    pub fn read(text: &str) -> Result<PathInfo, String> {
        PathInfo::from_json(&parse(text)?)
    }
}

impl Health {
    pub fn to_json(&self) -> Json {
        let mut paths = Vec::new();
        for path in &self.paths {
            paths.push(path.to_json());
        }
        Json::Object(vec![
            field("status", Json::text(self.status.as_str())),
            field("version", Json::text(self.version.as_str())),
            field("pid", Json::Int(self.pid as i64)),
            field(
                "uptime_sec",
                Json::Int(i64::try_from(self.uptime_sec).unwrap_or(i64::MAX)),
            ),
            field("started_at", Json::text(self.started_at.as_str())),
            field("paths", Json::Array(paths)),
        ])
    }

    pub fn read(text: &str) -> Result<Health, String> {
        let json = parse(text)?;
        let mut paths = Vec::new();
        match json.get("paths").and_then(Json::as_array) {
            Some(items) => {
                for item in items {
                    paths.push(PathInfo::from_json(item)?);
                }
            }
            None => return Err("нет списка `paths`".to_string()),
        }
        Ok(Health {
            status: text_of(&json, "status")?,
            version: text_of(&json, "version")?,
            pid: small_of(&json, "pid")?,
            uptime_sec: number_of(&json, "uptime_sec")?,
            started_at: text_of(&json, "started_at")?,
            paths,
        })
    }

    /// Ответ команды `daemon status`.
    pub fn describe(&self) -> String {
        let mut out = format!(
            "Демон code-index\n  статус:    {}\n  версия:    {}\n  PID:       {}\n  старт:     {}\n  uptime:    {}с\n  папок:     {}\n",
            self.status,
            self.version,
            self.pid,
            self.started_at,
            self.uptime_sec,
            self.paths.len()
        );
        for path in &self.paths {
            out.push_str(format!("    - [{}] {}", path.status.as_str(), path.path).as_str());
            if let Some(progress) = &path.progress {
                out.push_str(format!(" {}/{}", progress.files_done, progress.files_total).as_str());
                if let Some(percent) = progress.percent() {
                    out.push_str(format!(" ({percent}%)").as_str());
                }
            }
            if let Some(error) = &path.error {
                out.push_str(format!(" err: {error}").as_str());
            }
            if let Some(unread) = &path.unread_files {
                let names = unread.paths.join(", ");
                out.push_str(format!(" не прочитано файлов {}: {names}", unread.count).as_str());
            }
            out.push('\n');
        }
        out
    }
}

impl ReloadReport {
    pub fn to_json(&self) -> Json {
        let mut fields = vec![
            field("reloaded", Json::Bool(self.reloaded)),
            field("added", texts(self.added.as_slice())),
            field("removed", texts(self.removed.as_slice())),
            field("unchanged", texts(self.unchanged.as_slice())),
        ];
        if !self.restarted.is_empty() {
            fields.push(field("restarted", texts(self.restarted.as_slice())));
        }
        if !self.restart_required.is_empty() {
            fields.push(field(
                "restart_required",
                texts(self.restart_required.as_slice()),
            ));
        }
        if let Some(error) = &self.error {
            fields.push(field("error", Json::text(error.as_str())));
        }
        Json::Object(fields)
    }
}

/// Ответ `/stop`.
pub fn stopping(is_stopping: bool) -> Json {
    Json::Object(vec![field("stopping", Json::Bool(is_stopping))])
}
