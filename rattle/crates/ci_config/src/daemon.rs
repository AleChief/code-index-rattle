//! `daemon.toml`: какие папки индексировать и как отвечать клиентам.

use crate::home;
use crate::read::{Reader, Shape, View};
use std::path::Path;

/// Больше этого содержимое файла кода не хранится.
pub const MAX_CODE_FILE_SIZE: usize = 5 * 1024 * 1024;
/// С такого числа изменений оригинал разбирает папку целиком.
pub const BULK_BATCH_THRESHOLD: usize = 8000;

const PROMPT: &str = "Опиши в 2-3 предложениях, что делает эта 1С-процедура и какие \
     бизнес-термины она задействует. Верни только список ключевых \
     слов и фраз через запятую, без пояснений и нумерации.";

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DaemonConfig {
    pub daemon: DaemonSection,
    pub paths: Vec<PathEntry>,
    pub enrichment: Option<Enrichment>,
    pub indexer: IndexerSection,
    /// Адреса кэшей, которым сообщают об изменённых файлах.
    pub cache_targets: Vec<String>,
    /// `[tools].enabled`: разрешённые инструменты; пусто — все.
    pub tools: Vec<String>,
    pub mcp: McpSection,
    pub cap: CapSection,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DaemonSection {
    pub http_host: String,
    /// 0 — любой свободный.
    pub http_port: u16,
    pub log_level: String,
    /// Сколько папок строить одновременно при запуске.
    pub max_concurrent_initial: usize,
    pub check_for_updates: bool,
    pub update_check_interval_minutes: u32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct IndexerSection {
    pub max_code_file_size_bytes: Option<usize>,
    pub bulk_batch_threshold: Option<usize>,
    pub chunk_budget_bytes: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Enrichment {
    pub enabled: bool,
    pub provider: String,
    pub url: String,
    pub model: String,
    pub api_key_env: Option<String>,
    pub batch_size: u32,
    pub prompt_template: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct McpSection {
    pub sessions: Sessions,
    /// Инструменты, которым разрешены списки имён в одном вызове.
    pub mass_mode_tools: Vec<String>,
    /// Не отдавать в сессии строки, которые уже отданы.
    pub dedup_enabled: bool,
    pub default_repo: Option<String>,
    /// Предел одного вызова; 0 — без предела.
    pub tool_timeout_sec: u64,
    /// Сколько ждать, пока демон применит изменения.
    pub batch_wait_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sessions {
    pub idle_sec: u32,
    pub retention_sec: u32,
    pub max_saved: usize,
    pub cleanup_sec: u32,
}

/// Пределы размера ответа; `None` — значение по умолчанию.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CapSection {
    pub max_response_bytes: Option<usize>,
    pub max_response_bytes_hard: Option<usize>,
    pub max_function_body_chars: Option<usize>,
    pub cap_tools: Vec<String>,
    pub cap_enabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PathEntry {
    pub path: String,
    pub debounce_ms: Option<u64>,
    pub quick_window_ms: Option<u64>,
    pub batch_ms: Option<u64>,
    pub alias: Option<String>,
    pub language: Option<String>,
    pub max_code_file_size_bytes: Option<usize>,
    pub bulk_batch_threshold: Option<usize>,
    pub git: Option<bool>,
    pub git_path: Option<String>,
}

const FILE: Shape = Shape {
    name: "DaemonFileConfig",
    fields: &[
        "daemon",
        "paths",
        "enrichment",
        "indexer",
        "cache_targets",
        "tools",
        "mcp",
        "cap",
    ],
    is_strict: false,
};
const DAEMON: Shape = Shape {
    name: "DaemonSection",
    fields: &[
        "http_host",
        "http_port",
        "log_level",
        "max_concurrent_initial",
        "check_for_updates",
        "update_check_interval_minutes",
    ],
    is_strict: false,
};
const PATH: Shape = Shape {
    name: "PathEntry",
    fields: &[
        "path",
        "debounce_ms",
        "quick_window_ms",
        "batch_ms",
        "alias",
        "language",
        "max_code_file_size_bytes",
        "bulk_batch_threshold",
        "git",
        "git_path",
    ],
    is_strict: false,
};
const INDEXER: Shape = Shape {
    name: "IndexerSection",
    fields: &[
        "max_code_file_size_bytes",
        "bulk_batch_threshold",
        "chunk_budget_bytes",
    ],
    is_strict: false,
};
const ENRICHMENT: Shape = Shape {
    name: "EnrichmentConfig",
    fields: &[
        "enabled",
        "provider",
        "url",
        "model",
        "api_key_env",
        "batch_size",
        "prompt_template",
    ],
    is_strict: false,
};
const CACHE_TARGET: Shape = Shape {
    name: "CacheTargetEntry",
    fields: &["url"],
    is_strict: false,
};
const TOOLS: Shape = Shape {
    name: "ToolsSection",
    fields: &["enabled"],
    is_strict: false,
};
const MCP: Shape = Shape {
    name: "McpSection",
    fields: &[
        "sessions",
        "mass_mode_tools",
        "dedup_enabled",
        "default_repo",
        "tool_timeout_sec",
        "batch_wait_ms",
    ],
    is_strict: false,
};
const SESSIONS: Shape = Shape {
    name: "SessionSettings",
    fields: &["idle_sec", "retention_sec", "max_saved", "cleanup_sec"],
    is_strict: true,
};
const CAP: Shape = Shape {
    name: "CapSection",
    fields: &[
        "max_response_bytes",
        "max_response_bytes_hard",
        "max_function_body_chars",
        "cap_tools",
        "cap_enabled",
    ],
    is_strict: false,
};

impl Default for DaemonSection {
    fn default() -> DaemonSection {
        DaemonSection {
            http_host: "127.0.0.1".to_string(),
            http_port: 0,
            log_level: "info".to_string(),
            max_concurrent_initial: 1,
            check_for_updates: false,
            update_check_interval_minutes: 360,
        }
    }
}

impl Default for McpSection {
    fn default() -> McpSection {
        McpSection {
            sessions: Sessions::default(),
            mass_mode_tools: Vec::new(),
            dedup_enabled: true,
            default_repo: None,
            tool_timeout_sec: 120,
            batch_wait_ms: 5000,
        }
    }
}

impl Default for Sessions {
    fn default() -> Sessions {
        Sessions {
            idle_sec: 3600,
            retention_sec: 7 * 24 * 3600,
            max_saved: 1000,
            cleanup_sec: 900,
        }
    }
}

impl PathEntry {
    /// Заданный алиас или имя папки строчными буквами с `_` вместо пробелов.
    pub fn effective_alias(&self) -> String {
        if let Some(alias) = &self.alias {
            return alias.clone();
        }
        let name = match Path::new(self.path.as_str()).file_name() {
            Some(name) => name.to_str(),
            None => None,
        };
        match name {
            Some(name) => name.to_ascii_lowercase().replace(' ', "_"),
            None => "default".to_string(),
        }
    }

    pub fn max_code_file_size(&self, indexer: &IndexerSection) -> usize {
        match (
            self.max_code_file_size_bytes,
            indexer.max_code_file_size_bytes,
        ) {
            (Some(own), _) => own,
            (None, Some(common)) => common,
            (None, None) => MAX_CODE_FILE_SIZE,
        }
    }

    pub fn bulk_batch_threshold(&self, indexer: &IndexerSection) -> usize {
        match (self.bulk_batch_threshold, indexer.bulk_batch_threshold) {
            (Some(own), _) => own,
            (None, Some(common)) => common,
            (None, None) => BULK_BATCH_THRESHOLD,
        }
    }
}

impl Enrichment {
    pub fn signature(&self) -> String {
        format!("{}:{}", self.provider, self.model)
    }
}

pub fn load(path: &str) -> Result<DaemonConfig, String> {
    parse(home::read(path)?.as_str())
}

/// Настройки из `CODE_INDEX_HOME`; если файла нет — пустые.
pub fn load_or_default() -> Result<DaemonConfig, String> {
    let path = home::config_file()?;
    if !home::exists(path.as_str()) {
        return Ok(DaemonConfig::default());
    }
    load(path.as_str())
}

pub fn parse(text: &str) -> Result<DaemonConfig, String> {
    match read_file(text) {
        Ok(config) => Ok(config),
        Err(message) => Err(format!("Ошибка парсинга daemon.toml: {message}")),
    }
}

fn read_file(text: &str) -> Result<DaemonConfig, String> {
    let table = ci_toml::parse_table(text)?;
    let reader = Reader { text };
    let mut config = DaemonConfig::default();
    for entry in reader.section(View::Table(&table), &FILE)?.entries {
        match entry.name {
            "daemon" => config.daemon = read_daemon(&reader, entry.value)?,
            "paths" => {
                for item in reader.list(entry.value)? {
                    config.paths.push(read_path(&reader, item)?);
                }
            }
            "enrichment" => config.enrichment = Some(read_enrichment(&reader, entry.value)?),
            "indexer" => config.indexer = read_indexer(&reader, entry.value)?,
            "cache_targets" => {
                for item in reader.list(entry.value)? {
                    config.cache_targets.push(read_target(&reader, item)?);
                }
            }
            "tools" => {
                for entry in reader.section(entry.value, &TOOLS)?.entries {
                    config.tools = reader.texts(entry.value)?;
                }
            }
            "mcp" => config.mcp = read_mcp(&reader, entry.value)?,
            _ => config.cap = read_cap(&reader, entry.value)?,
        }
    }
    Ok(config)
}

fn read_daemon<'a>(reader: &Reader<'a>, value: View<'a>) -> Result<DaemonSection, String> {
    let mut out = DaemonSection::default();
    for entry in reader.section(value, &DAEMON)?.entries {
        let value = entry.value;
        match entry.name {
            "http_host" => out.http_host = reader.text(value)?,
            "http_port" => out.http_port = reader.port(value)?,
            "log_level" => out.log_level = reader.text(value)?,
            "max_concurrent_initial" => out.max_concurrent_initial = reader.size(value)?,
            "check_for_updates" => out.check_for_updates = reader.flag(value)?,
            _ => out.update_check_interval_minutes = reader.positive(value)?,
        }
    }
    Ok(out)
}

fn read_path<'a>(reader: &Reader<'a>, value: View<'a>) -> Result<PathEntry, String> {
    let mut out = PathEntry::default();
    let section = reader.section(value, &PATH)?;
    let mut has_path = false;
    for entry in &section.entries {
        let value = entry.value;
        match entry.name {
            "path" => {
                out.path = reader.path(value)?;
                has_path = true;
            }
            "debounce_ms" => out.debounce_ms = Some(reader.long(value)?),
            "quick_window_ms" => out.quick_window_ms = Some(reader.long(value)?),
            "batch_ms" => out.batch_ms = Some(reader.long(value)?),
            "alias" => out.alias = Some(reader.text(value)?),
            "language" => out.language = Some(reader.text(value)?),
            "max_code_file_size_bytes" => {
                out.max_code_file_size_bytes = Some(reader.size(value)?);
            }
            "bulk_batch_threshold" => out.bulk_batch_threshold = Some(reader.size(value)?),
            "git" => out.git = Some(reader.flag(value)?),
            _ => out.git_path = Some(reader.path(value)?),
        }
    }
    if !has_path {
        return Err(reader.missing(&section, &PATH, "path"));
    }
    Ok(out)
}

fn read_target<'a>(reader: &Reader<'a>, value: View<'a>) -> Result<String, String> {
    let section = reader.section(value, &CACHE_TARGET)?;
    match section.entries.first() {
        Some(entry) => reader.text(entry.value),
        None => Err(reader.missing(&section, &CACHE_TARGET, "url")),
    }
}

fn read_indexer<'a>(reader: &Reader<'a>, value: View<'a>) -> Result<IndexerSection, String> {
    let mut out = IndexerSection::default();
    for entry in reader.section(value, &INDEXER)?.entries {
        let size = Some(reader.size(entry.value)?);
        match entry.name {
            "max_code_file_size_bytes" => out.max_code_file_size_bytes = size,
            "bulk_batch_threshold" => out.bulk_batch_threshold = size,
            _ => out.chunk_budget_bytes = size,
        }
    }
    Ok(out)
}

fn read_enrichment<'a>(reader: &Reader<'a>, value: View<'a>) -> Result<Enrichment, String> {
    let mut out = Enrichment {
        enabled: false,
        provider: "openai_compatible".to_string(),
        url: String::new(),
        model: String::new(),
        api_key_env: None,
        batch_size: 20,
        prompt_template: PROMPT.to_string(),
    };
    let section = reader.section(value, &ENRICHMENT)?;
    let mut has_url = false;
    let mut has_model = false;
    for entry in &section.entries {
        let value = entry.value;
        match entry.name {
            "enabled" => out.enabled = reader.flag(value)?,
            "provider" => out.provider = reader.text(value)?,
            "url" => {
                out.url = reader.text(value)?;
                has_url = true;
            }
            "model" => {
                out.model = reader.text(value)?;
                has_model = true;
            }
            "api_key_env" => out.api_key_env = Some(reader.text(value)?),
            "batch_size" => out.batch_size = reader.small(value)?,
            _ => out.prompt_template = reader.text(value)?,
        }
    }
    if !has_url {
        return Err(reader.missing(&section, &ENRICHMENT, "url"));
    }
    if !has_model {
        return Err(reader.missing(&section, &ENRICHMENT, "model"));
    }
    Ok(out)
}

fn read_mcp<'a>(reader: &Reader<'a>, value: View<'a>) -> Result<McpSection, String> {
    let mut out = McpSection::default();
    for entry in reader.section(value, &MCP)?.entries {
        let value = entry.value;
        match entry.name {
            "sessions" => out.sessions = read_sessions(reader, value)?,
            "mass_mode_tools" => out.mass_mode_tools = reader.texts(value)?,
            "dedup_enabled" => out.dedup_enabled = reader.flag(value)?,
            "default_repo" => out.default_repo = Some(reader.text(value)?),
            "tool_timeout_sec" => out.tool_timeout_sec = reader.long(value)?,
            _ => out.batch_wait_ms = reader.long(value)?,
        }
    }
    Ok(out)
}

fn read_sessions<'a>(reader: &Reader<'a>, owner: View<'a>) -> Result<Sessions, String> {
    let mut out = Sessions::default();
    for entry in reader.section(owner, &SESSIONS)?.entries {
        let value = entry.value;
        match entry.name {
            "idle_sec" => out.idle_sec = reader.small(value)?,
            "retention_sec" => out.retention_sec = reader.small(value)?,
            "max_saved" => out.max_saved = reader.size(value)?,
            "cleanup_sec" => out.cleanup_sec = reader.small(value)?,
            _ => return Err(reader.unknown_field(value, owner, &SESSIONS)),
        }
    }
    Ok(out)
}

fn read_cap<'a>(reader: &Reader<'a>, value: View<'a>) -> Result<CapSection, String> {
    let mut out = CapSection::default();
    for entry in reader.section(value, &CAP)?.entries {
        let value = entry.value;
        match entry.name {
            "max_response_bytes" => out.max_response_bytes = Some(reader.size(value)?),
            "max_response_bytes_hard" => out.max_response_bytes_hard = Some(reader.size(value)?),
            "max_function_body_chars" => out.max_function_body_chars = Some(reader.size(value)?),
            "cap_tools" => out.cap_tools = reader.texts(value)?,
            _ => out.cap_enabled = Some(reader.flag(value)?),
        }
    }
    Ok(out)
}
