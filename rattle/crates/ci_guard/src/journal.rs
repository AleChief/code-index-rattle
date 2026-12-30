//! Журнал решений хука (необязательный): одно решение — одна строка JSON.
//!
//! Включается ключом `events_db` конфига. Там может стоять путь к общей с другими хуками базе
//! SQLite, поэтому порт пишет не в неё, а рядом: к имени добавляется `.jsonl`.
//!
//! Хуки разных вызовов пишут одновременно, поэтому каждый берёт блокировку на `ИМЯ.jsonl.lock`.
//! Она отдельная, потому что уборка заменяет сам журнал новым файлом.
//! Ошибка журнала на решение хука не влияет.

use ci_index::clock;
use ci_json::Json;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Сколько ждать соседний хук.
const PATIENCE: Duration = Duration::from_millis(2000);
const PAUSE: Duration = Duration::from_millis(5);
/// Записи старше убираются: 90 дней.
const KEEP_SECONDS: i64 = 90 * 86_400;
/// Уборка — раз в столько байт журнала, это около тысячи записей.
const CLEANING_STEP: u64 = 1 << 20;

pub struct Event<'a> {
    /// `allow`, `deny`, `skip` или `inject`.
    pub decision: &'a str,
    /// JSON, пришедший хуку.
    pub input: &'a Json,
    pub target: Option<&'a str>,
    pub reason: Option<&'a str>,
    pub details: Json,
    pub started: Instant,
}

/// Дописывает событие в `<events_db>.jsonl`. Каталога нет — не создаёт его и ничего не пишет.
pub fn record(events_db: &str, event: &Event<'_>) {
    let is_ready = match Path::new(events_db).parent() {
        Some(folder) => folder.is_dir(),
        None => false,
    };
    if is_ready {
        let _ = append(format!("{events_db}.jsonl").as_str(), event);
    }
}

/// Время UTC: `2026-12-23T22:45:00.123Z`.
fn timestamp(since_epoch: Duration) -> String {
    let text = clock::format(since_epoch.as_secs() as i64).replace(' ', "T");
    format!("{text}.{:03}Z", since_epoch.subsec_millis())
}

fn line_of(event: &Event<'_>, time: &str) -> String {
    let text = |value: Option<&str>| match value {
        Some(value) => Json::text(value),
        None => Json::Null,
    };
    let sent = |key: &str| match event.input.get(key) {
        Some(value) => text(value.as_str()),
        None => Json::Null,
    };
    let entrypoint = std::env::var("CLAUDE_CODE_ENTRYPOINT").unwrap_or_default();
    let elapsed = event.started.elapsed().as_millis() as i64;
    let fields = [
        ("ts", Json::text(time)),
        ("hook", Json::text("code-index-guard")),
        ("event", sent("hook_event_name")),
        ("session_id", sent("session_id")),
        ("agent_id", sent("agent_id")),
        (
            "entrypoint",
            if entrypoint.is_empty() {
                Json::Null
            } else {
                Json::String(entrypoint)
            },
        ),
        ("cwd", sent("cwd")),
        ("tool_name", sent("tool_name")),
        ("target", text(event.target)),
        ("decision", Json::text(event.decision)),
        ("reason", text(event.reason)),
        ("duration_ms", Json::Int(elapsed)),
        ("details", event.details.clone()),
    ];
    let mut object = Vec::new();
    for (name, value) in fields {
        object.push((name.to_string(), value));
    }
    let mut line = Json::Object(object).to_text();
    line.push('\n');
    line
}

fn append(path: &str, event: &Event<'_>) -> io::Result<()> {
    let guard = OpenOptions::new()
        .append(true)
        .create(true)
        .open(format!("{path}.lock"))?;
    wait_for(&guard)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let line = line_of(event, timestamp(now).as_str());
    let mut journal = OpenOptions::new().append(true).create(true).open(path)?;
    let before = journal.metadata()?.len();
    if let Err(error) = journal.write_all(line.as_bytes()) {
        // Диск полон: оборванная строка испортила бы и следующую.
        let _ = journal.set_len(before);
        return Err(error);
    }
    let after = before + line.len() as u64;
    if before / CLEANING_STEP != after / CLEANING_STEP {
        let oldest = now.saturating_sub(Duration::from_secs(KEEP_SECONDS as u64));
        clean(path, timestamp(oldest).as_str())?;
    }
    Ok(())
}

/// Блокировка снимается сама, когда файл закроется.
fn wait_for(guard: &File) -> io::Result<()> {
    let started = Instant::now();
    while guard.try_lock().is_err() {
        if started.elapsed() > PATIENCE {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        std::thread::sleep(PAUSE);
    }
    Ok(())
}

/// Убирает начало журнала до первой записи не старше `oldest`. Вызывать под блокировкой.
pub fn clean(path: &str, oldest: &str) -> io::Result<()> {
    let text = std::fs::read_to_string(path)?;
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        // Поле `ts` стоит первым, а время одной длины сравнивается как текст.
        let is_old = match line.strip_prefix("{\"ts\":\"") {
            Some(rest) => rest < oldest,
            None => true,
        };
        if !is_old {
            break;
        }
        start += line.len();
    }
    if start == 0 {
        return Ok(());
    }
    let fresh = format!("{path}.new");
    std::fs::write(fresh.as_str(), &text[start..])?;
    std::fs::rename(fresh.as_str(), path)
}
