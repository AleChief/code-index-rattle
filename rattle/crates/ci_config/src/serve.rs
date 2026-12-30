//! `serve.toml`: на какой машине какой репозиторий. Файл одинаков на всех машинах.

use crate::home;
use crate::read::{Reader, Shape, View};
use ci_toml::{Table, Value};
use std::net::IpAddr;

/// Порт `serve`, если в записи он не указан.
pub const DEFAULT_REMOTE_PORT: u16 = 8011;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ServeConfig {
    pub me: Me,
    pub paths: Vec<Remote>,
    pub pool: Pool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Me {
    pub ip: String,
    /// Как и в оригинале, читается, но не проверяется.
    pub token: Option<String>,
    /// Значения заголовка `Host`, которые принимает `/mcp` кроме адреса самого сервера.
    pub allowed_hosts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Remote {
    pub alias: String,
    pub ip: String,
    pub port: Option<u16>,
}

/// Настройки соединений с SQLite. У порта базы нет, поля только проверяются.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pool {
    pub pool_size: Option<usize>,
    pub per_conn_cache_kib: Option<usize>,
    pub busy_timeout_ms: Option<u32>,
    pub reserve_for_short_requests: bool,
}

impl Pool {
    /// С какими настройками работал бы оригинал: незаданные и нулевые заменяются.
    pub fn resolved(&self) -> Pool {
        let filled = |value: Option<usize>, zero: usize, standard: usize| match value {
            Some(0) => Some(zero),
            Some(value) => Some(value),
            None => Some(standard),
        };
        Pool {
            pool_size: filled(self.pool_size, 1, 4),
            per_conn_cache_kib: filled(self.per_conn_cache_kib, 16_384, 16_384),
            busy_timeout_ms: Some(self.busy_timeout_ms.unwrap_or(5_000)),
            reserve_for_short_requests: self.reserve_for_short_requests,
        }
    }
}

const FILE: Shape = Shape {
    name: "ServeFileConfig",
    fields: &["me", "paths", "pool"],
    is_strict: false,
};
const ME: Shape = Shape {
    name: "MeSection",
    fields: &["ip", "token", "allowed_hosts"],
    is_strict: false,
};
const REMOTE: Shape = Shape {
    name: "ServePathEntry",
    fields: &["alias", "ip", "port"],
    is_strict: false,
};
const POOL: Shape = Shape {
    name: "PoolSettings",
    fields: &[
        "pool_size",
        "per_conn_cache_kib",
        "busy_timeout_ms",
        "reserve_for_short_requests",
    ],
    is_strict: false,
};

impl Remote {
    pub fn effective_port(&self) -> u16 {
        self.port.unwrap_or(DEFAULT_REMOTE_PORT)
    }
}

pub fn load(path: &str) -> Result<ServeConfig, String> {
    let config = parse(home::read(path)?.as_str())?;
    validate(&config)?;
    Ok(config)
}

/// Настройки из `folder/serve.toml`; `None` — файла нет, сервер работает без федерации.
pub fn load_from_folder(folder: &str) -> Result<Option<ServeConfig>, String> {
    let path = home::join(folder, "serve.toml");
    if !home::exists(path.as_str()) {
        return Ok(None);
    }
    Ok(Some(load(path.as_str())?))
}

pub fn parse(text: &str) -> Result<ServeConfig, String> {
    let table = match ci_toml::parse_table(text) {
        Ok(table) => table,
        Err(message) => {
            // Где кончается токен, без разбора неизвестно: после него строки не показываются.
            let line = line_of(message.as_str());
            let is_hidden = mentions_token(text, 1, line);
            return failed(without_line(message, is_hidden));
        }
    };
    match read_file(text, &table) {
        Ok(config) => Ok(config),
        Err(message) => {
            let line = line_of(message.as_str());
            let is_hidden = mentions_token(text, line, line)
                || token_lines(text, &table)
                    .is_some_and(|(first, last)| line >= first && line <= last);
            failed(without_line(message, is_hidden))
        }
    }
}

fn failed(message: String) -> Result<ServeConfig, String> {
    Err(format!("Ошибка парсинга serve.toml: {message}"))
}

/// Номер строки файла, в которой стоит байт `at`.
fn line_at(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    let mut line = 1;
    let mut i = 0;
    while i < at && i < bytes.len() {
        if bytes[i] == b'\n' {
            line += 1;
        }
        i += 1;
    }
    line
}

/// Номер строки файла из начала ошибки: `TOML parse error at line 3, column 9`.
fn line_of(message: &str) -> usize {
    let mut number = 0usize;
    for c in message.bytes() {
        if c.is_ascii_digit() {
            number = number
                .saturating_mul(10)
                .saturating_add(usize::from(c - b'0'));
        } else if number > 0 {
            break;
        }
    }
    number
}

/// Есть ли слово `token` в строках файла с `first` по `last`.
fn mentions_token(text: &str, first: usize, last: usize) -> bool {
    let mut number = 0;
    for line in text.split('\n') {
        number += 1;
        if number >= first && number <= last && line.to_ascii_lowercase().contains("token") {
            return true;
        }
    }
    false
}

/// Первая и последняя строка, которые занимает значение `[me].token`.
fn token_lines(text: &str, table: &Table) -> Option<(usize, usize)> {
    let mut place = None;
    for section in table.all() {
        if section.key != "me" {
            continue;
        }
        match &section.item.value {
            Value::Table(me) | Value::Inline(me) => {
                for field in me.all() {
                    if field.key == "token" {
                        place = Some((field.item.start, field.item.end));
                    }
                }
            }
            // Раздел массивом: значения в порядке полей, токен второй.
            Value::Array(items) => {
                if let Some(item) = items.get(1) {
                    place = Some((item.start, item.end));
                }
            }
            _ => {}
        }
    }
    let (start, end) = place?;
    Some((line_at(text, start), line_at(text, end)))
}

/// Ошибка без самой строки файла: место и причина остаются.
fn without_line(message: String, is_hidden: bool) -> String {
    if !is_hidden {
        return message;
    }
    let mut out = String::new();
    let mut at = 0;
    for part in message.splitn(5, '\n') {
        // Начало, черта, строка файла, указатель на знак, причина.
        match at {
            2 => out.push_str("  | (строка не показана: в ней может быть токен)\n"),
            3 => {}
            4 => out.push_str(part),
            _ => {
                out.push_str(part);
                out.push('\n');
            }
        }
        at += 1;
    }
    out
}

/// Проверяет адреса, порты и единственность алиасов.
pub fn validate(config: &ServeConfig) -> Result<(), String> {
    if config.me.ip.trim().is_empty() {
        return Err("[me].ip пустой — укажите IP собственной машины.".to_string());
    }
    if let Err(error) = config.me.ip.parse::<IpAddr>() {
        return Err(format!(
            "[me].ip = {:?} не является IP-адресом: {error}",
            config.me.ip
        ));
    }
    let mut at = 0;
    while at < config.paths.len() {
        let entry = &config.paths[at];
        if entry.alias.trim().is_empty() {
            return Err(format!("[[paths]] #{at}: alias пустой."));
        }
        let place = format!("[[paths]] #{at} (alias='{}')", entry.alias);
        if entry.ip.trim().is_empty() {
            return Err(format!("{place}: ip пустой."));
        }
        if let Err(error) = entry.ip.parse::<IpAddr>() {
            return Err(format!(
                "{place}: ip = {:?} не является IP-адресом: {error}",
                entry.ip
            ));
        }
        if entry.port == Some(0) {
            return Err(format!("{place}: port = 0 недопустим (зарезервирован)."));
        }
        for earlier in &config.paths[..at] {
            if earlier.alias == entry.alias {
                return Err(format!(
                    "Алиас '{}' встречается в [[paths]] более одного раза — алиасы должны быть уникальны.",
                    entry.alias
                ));
            }
        }
        at += 1;
    }
    Ok(())
}

fn read_file(text: &str, table: &Table) -> Result<ServeConfig, String> {
    let reader = Reader { text };
    let mut out = ServeConfig::default();
    let section = reader.section(View::Table(table), &FILE)?;
    let mut has_me = false;
    for entry in &section.entries {
        match entry.name {
            "me" => {
                out.me = read_me(&reader, entry.value)?;
                has_me = true;
            }
            "paths" => {
                for item in reader.list(entry.value)? {
                    out.paths.push(read_remote(&reader, item)?);
                }
            }
            _ => out.pool = read_pool(&reader, entry.value)?,
        }
    }
    if !has_me {
        return Err(reader.missing(&section, &FILE, "me"));
    }
    Ok(out)
}

fn read_me<'a>(reader: &Reader<'a>, value: View<'a>) -> Result<Me, String> {
    let mut out = Me::default();
    let section = reader.section(value, &ME)?;
    let mut has_ip = false;
    for entry in &section.entries {
        match entry.name {
            "ip" => {
                out.ip = reader.text(entry.value)?;
                has_ip = true;
            }
            "token" => out.token = Some(reader.secret(entry.value)?),
            _ => out.allowed_hosts = reader.texts(entry.value)?,
        }
    }
    if !has_ip {
        return Err(reader.missing(&section, &ME, "ip"));
    }
    Ok(out)
}

fn read_remote<'a>(reader: &Reader<'a>, value: View<'a>) -> Result<Remote, String> {
    let mut out = Remote::default();
    let section = reader.section(value, &REMOTE)?;
    let mut has_alias = false;
    let mut has_ip = false;
    for entry in &section.entries {
        match entry.name {
            "alias" => {
                out.alias = reader.text(entry.value)?;
                has_alias = true;
            }
            "ip" => {
                out.ip = reader.text(entry.value)?;
                has_ip = true;
            }
            _ => out.port = Some(reader.port(entry.value)?),
        }
    }
    if !has_alias {
        return Err(reader.missing(&section, &REMOTE, "alias"));
    }
    if !has_ip {
        return Err(reader.missing(&section, &REMOTE, "ip"));
    }
    Ok(out)
}

fn read_pool<'a>(reader: &Reader<'a>, value: View<'a>) -> Result<Pool, String> {
    let mut out = Pool::default();
    for entry in reader.section(value, &POOL)?.entries {
        match entry.name {
            "pool_size" => out.pool_size = Some(reader.size(entry.value)?),
            "per_conn_cache_kib" => out.per_conn_cache_kib = Some(reader.size(entry.value)?),
            "busy_timeout_ms" => out.busy_timeout_ms = Some(reader.small(entry.value)?),
            _ => out.reserve_for_short_requests = reader.flag(entry.value)?,
        }
    }
    Ok(out)
}
