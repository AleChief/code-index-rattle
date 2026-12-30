//! Что обслуживает сервер и с какими настройками: из командной строки, `daemon.toml` и
//! `serve.toml`.

use ci_config::daemon::{PathEntry, Sessions};
use ci_config::repos::{self, GitSettings};
use ci_config::serve::{self, ServeConfig};
use ci_config::{DaemonConfig, daemon, home};
use ci_daemon::{languages, log};
use ci_tools::Limits;
use std::time::Duration;

/// Дополнительные значения заголовка `Host` через запятую.
const ALLOWED_HOSTS: &str = "CODE_INDEX_ALLOWED_HOSTS";
/// Сайты, страницам которых можно обращаться к серверу, через запятую.
const ALLOWED_ORIGINS: &str = "CODE_INDEX_ALLOWED_ORIGINS";
const CONFIG_WARNING: &str = "serve запущен с --path без --config: настройки [tools], [mcp] и [cap] из daemon.toml не применяются. Передайте --config <путь к daemon.toml>.";

/// Репозиторий на другой машине.
#[derive(Debug, Clone, PartialEq)]
pub struct Peer {
    pub alias: String,
    pub ip: String,
    /// Порт её сервера.
    pub port: u16,
}

/// Репозиторий сервера.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Place {
    pub alias: String,
    pub dir: String,
    /// Язык из `daemon.toml`; `None` — определяется по папке.
    pub language: Option<String>,
    pub git: GitSettings,
    pub max_code_file_size: Option<u64>,
    /// Назван в `--path`: индекс готовится сразу, не дожидаясь вызова.
    pub is_named: bool,
    /// Репозиторий лежит на другой машине, и папки у него нет.
    pub peer: Option<Peer>,
    /// Порт из `serve.toml`.
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// `[tools].enabled`; пусто — разрешены все инструменты.
    pub allowed_tools: Vec<String>,
    pub mass_mode_tools: Vec<String>,
    pub dedup_enabled: bool,
    pub default_repo: Option<String>,
    pub tool_timeout: Option<Duration>,
    /// Сколько ждать, пока демон применит изменения.
    pub batch_wait: Duration,
    pub limits: Limits,
    pub sessions: Sessions,
    /// Языки папок, которых сервер не обслуживает: их инструменты нужны репозиториям на
    /// других машинах.
    pub languages: Vec<String>,
    /// Что `health` скажет о пропущенных настройках.
    pub warning: Option<String>,
}

/// Федеративный режим: список машин и репозиториев из `serve.toml`.
#[derive(Debug, Clone, PartialEq)]
pub struct Federation {
    pub file: String,
    pub config: ServeConfig,
    /// `daemon.toml`, с которым сервер запущен.
    pub daemon: DaemonConfig,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// По возрастанию алиаса.
    pub places: Vec<Place>,
    pub settings: Settings,
    /// `daemon.toml`, за правками которого надо следить.
    pub config_file: Option<String>,
    pub federation: Option<Federation>,
}

impl Settings {
    pub fn standard() -> Settings {
        Settings::of(&DaemonConfig::default())
    }

    pub fn of(config: &DaemonConfig) -> Settings {
        let standard = Limits::standard();
        let cap = &config.cap;
        let hard = match cap.max_response_bytes_hard {
            Some(bytes) if bytes > 0 => bytes,
            // Нулевой потолок означал бы «без предела», ровно наоборот смыслу.
            _ => standard.response_bytes_hard,
        };
        let mcp = &config.mcp;
        let default_repo = match &mcp.default_repo {
            Some(alias) if !alias.trim().is_empty() => Some(alias.trim().to_string()),
            _ => None,
        };
        Settings {
            allowed_tools: config.tools.clone(),
            mass_mode_tools: mcp.mass_mode_tools.clone(),
            dedup_enabled: mcp.dedup_enabled,
            default_repo,
            tool_timeout: if mcp.tool_timeout_sec == 0 {
                None
            } else {
                Some(Duration::from_secs(mcp.tool_timeout_sec))
            },
            batch_wait: Duration::from_millis(mcp.batch_wait_ms),
            limits: Limits {
                response_bytes: cap.max_response_bytes.unwrap_or(standard.response_bytes),
                response_bytes_hard: hard,
                body_chars: cap.max_function_body_chars.unwrap_or(standard.body_chars),
                cut_lists: if cap.cap_enabled == Some(false) {
                    Vec::new()
                } else if cap.cap_tools.is_empty() {
                    standard.cut_lists
                } else {
                    cap.cap_tools.clone()
                },
                deadline: None,
            },
            sessions: mcp.sessions,
            languages: Vec::new(),
            warning: None,
        }
    }
}

fn place_of(entry: &PathEntry, config: &DaemonConfig) -> Place {
    Place {
        alias: entry.effective_alias(),
        dir: entry.path.clone(),
        language: entry.language.clone(),
        git: repos::git_settings(entry.git, &entry.git_path),
        max_code_file_size: u64::try_from(entry.max_code_file_size(&config.indexer)).ok(),
        ..Place::default()
    }
}

/// Репозитории из `--path [ALIAS=]DIR`.
fn places_of(paths: &[String]) -> Result<Vec<Place>, String> {
    let mut places = Vec::new();
    for raw in paths {
        let (alias, dir) = match raw.split_once('=') {
            Some((alias, dir)) => (alias.trim(), dir),
            None => ("default", raw.as_str()),
        };
        if alias.is_empty() {
            return Err(format!("Пустой alias в --path '{raw}'. Формат: alias=dir."));
        }
        places.push(Place {
            alias: alias.to_string(),
            dir: dir.to_string(),
            is_named: true,
            ..Place::default()
        });
    }
    Ok(places)
}

/// Проверяет алиасы и ставит репозитории по порядку: так их держит оригинал.
fn in_order(mut places: Vec<Place>) -> Result<Vec<Place>, String> {
    let mut at = 0;
    while at < places.len() {
        let mut other = 0;
        while other < at {
            if places[other].alias == places[at].alias {
                return Err(format!(
                    "Алиас репо '{}' указан дважды — алиасы должны быть уникальны.",
                    places[at].alias
                ));
            }
            other += 1;
        }
        at += 1;
    }
    places.sort_by(|a, b| a.alias.cmp(&b.alias));
    Ok(places)
}

/// Есть ли в `daemon.toml` секции, которые без `--config` не действуют. Повреждённый файл
/// предупреждения не даёт: его разбор — дело `--config`.
fn has_ignored_sections() -> bool {
    let Ok(path) = home::config_file() else {
        return false;
    };
    match home::read(path.as_str()) {
        Ok(text) => declares_sections(text.as_str()),
        Err(_) => false,
    }
}

pub fn declares_sections(text: &str) -> bool {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Ok(table) = ci_toml::parse(text) else {
        return false;
    };
    for name in ["tools", "mcp", "cap"] {
        if let Some(section) = table.get(name) {
            if section.as_object().is_some() {
                return true;
            }
        }
    }
    false
}

/// Обслуживание папок без `serve.toml`.
pub fn single(paths: &[String], config_file: Option<&str>) -> Result<Plan, String> {
    let mut settings = Settings::standard();
    let mut places = places_of(paths)?;
    if let Some(file) = config_file {
        let config = match daemon::load(file) {
            Ok(config) => config,
            Err(error) => return Err(format!("чтение конфигурации {file}: {error}")),
        };
        for warning in repos::git_warnings(&config) {
            log::warn(warning);
        }
        settings = Settings::of(&config);
        if paths.is_empty() {
            if config.paths.is_empty() {
                return Err(format!(
                    "В {file} нет ни одной секции [[paths]] — укажите --path или добавьте пути в \
                     конфиг."
                ));
            }
            for entry in &config.paths {
                places.push(place_of(entry, &config));
            }
        } else {
            apply_entries(&mut places, &config);
        }
    } else if has_ignored_sections() {
        log::warn(CONFIG_WARNING.to_string());
        settings.warning = Some(CONFIG_WARNING.to_string());
    }
    if places.is_empty() {
        places.push(Place {
            alias: "default".to_string(),
            dir: ".".to_string(),
            is_named: true,
            ..Place::default()
        });
    }
    Ok(Plan {
        places: in_order(places)?,
        settings,
        config_file: match config_file {
            Some(file) => Some(file.to_string()),
            None => None,
        },
        federation: None,
    })
}

/// Язык и git у папок из `--path` задают записи `[[paths]]` с тем же алиасом.
fn apply_entries(places: &mut [Place], config: &DaemonConfig) {
    for place in places {
        for entry in &config.paths {
            if entry.effective_alias() == place.alias {
                place.language = entry.language.clone();
                place.git = repos::git_settings(entry.git, &entry.git_path);
            }
        }
    }
}

/// Записи `[[paths]]` перечитанного файла: из них берутся языки и настройки git.
pub fn reload(file: &str) -> Result<Vec<Place>, String> {
    let config = daemon::load(file)?;
    for warning in repos::git_warnings(&config) {
        log::warn(warning);
    }
    let mut places = Vec::new();
    for entry in &config.paths {
        places.push(place_of(entry, &config));
    }
    Ok(places)
}

/// `serve.toml`, если с ним надо работать: он действует только у HTTP и без `--path`.
pub fn federation_file(
    transport: &str,
    paths: &[String],
    given: Option<&str>,
) -> Result<Option<String>, String> {
    if transport != "http" || !paths.is_empty() {
        return Ok(None);
    }
    if let Some(file) = given {
        if !home::exists(file) {
            return Err(format!("--serve-config={file} не существует."));
        }
        return Ok(Some(file.to_string()));
    }
    let file = home::serve_config_file()?;
    if home::exists(file.as_str()) {
        Ok(Some(file))
    } else {
        Ok(None)
    }
}

/// Федеративный режим.
pub fn federated(file: &str, config_file: Option<&str>) -> Result<Plan, String> {
    log::info(format!("Федеративный режим: serve.toml={file}"));
    let serve = serve::load(file)?;
    warn_token(&serve);
    let is_given = config_file.is_some();
    let (config, config_file) = match config_file {
        Some(file) => (daemon::load(file)?, file.to_string()),
        None => (daemon::load_or_default()?, home::config_file()?),
    };
    let mut settings = Settings::of(&config);
    if is_given {
        settings.languages = languages_of(&config);
    }
    let places = federated_places(&serve, &config)?;
    let mut aliases = Vec::new();
    let mut remote = 0;
    for place in &places {
        aliases.push(place.alias.as_str());
        if place.peer.is_some() {
            remote += 1;
        }
    }
    log::info(format!(
        "Реестр федерации: {} репо ({} local, {remote} remote): {aliases:?}",
        places.len(),
        places.len() - remote
    ));
    Ok(Plan {
        places,
        settings,
        federation: Some(Federation {
            file: file.to_string(),
            config: serve,
            daemon: config,
        }),
        config_file: Some(config_file),
    })
}

/// Говорит журналу, что токен не защищает: задавший его думает иначе. Самого токена в строке нет.
pub fn warn_token(serve: &ServeConfig) {
    let token = serve.me.token.as_deref().unwrap_or("");
    if !token.trim().is_empty() {
        log::warn(
            "[me].token в serve.toml не проверяется: доступ ограничивает только список адресов. \
             Для работы по сети нужен прокси с TLS и токеном, см. rattle/deploy/proxy"
                .to_string(),
        );
    }
}

/// Языки всех папок `daemon.toml`: заданные или определённые по папке.
pub fn languages_of(config: &DaemonConfig) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for entry in &config.paths {
        let root = home::canonical(entry.path.as_str());
        if let Some(language) = languages::language_of(&entry.language, root.as_str()) {
            if !out.contains(&language) {
                out.push(language);
            }
        }
    }
    out
}

/// Репозитории всех машин по возрастанию алиаса.
pub fn federated_places(serve: &ServeConfig, config: &DaemonConfig) -> Result<Vec<Place>, String> {
    for warning in repos::git_warnings(config) {
        log::warn(warning);
    }
    let (found, warnings) = repos::merge(serve, config);
    for warning in warnings {
        log::warn(warning);
    }
    let mut places = Vec::new();
    for repo in &found {
        let Some(root) = &repo.root else {
            places.push(Place {
                alias: repo.alias.clone(),
                peer: Some(Peer {
                    alias: repo.alias.clone(),
                    ip: repo.ip.trim().to_string(),
                    port: repo.port,
                }),
                port: repo.port,
                ..Place::default()
            });
            continue;
        };
        for entry in &config.paths {
            // Как в карте оригинала, из записей с одним алиасом действует последняя.
            if entry.effective_alias() == repo.alias {
                places.retain(|place: &Place| place.alias != repo.alias);
                places.push(Place {
                    dir: root.clone(),
                    git: repo.git.clone(),
                    port: repo.port,
                    ..place_of(entry, config)
                });
            }
        }
    }
    in_order(places)
}

/// Чужие источники, которые разрешил хозяин сервера: `https://хост`, `https://хост:порт`.
pub fn allowed_origins() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(list) = std::env::var(ALLOWED_ORIGINS) {
        for origin in list.split(',') {
            if !origin.trim().is_empty() {
                out.push(origin.trim().to_string());
            }
        }
    }
    out
}

/// Значения `Host`, которые принимает `/mcp` кроме `localhost`: адрес привязки, затем
/// перечисленное в `serve.toml` и в окружении.
pub fn allowed_hosts(bind_host: &str, configured: &[String]) -> Vec<String> {
    let mut wanted: Vec<String> = Vec::new();
    let host = bind_host.trim();
    // «Любой адрес» значением заголовка не бывает.
    if !["", "0.0.0.0", "::", "[::]"].contains(&host) {
        wanted.push(host.to_string());
    }
    for host in configured {
        wanted.push(host.trim().to_string());
    }
    if let Ok(list) = std::env::var(ALLOWED_HOSTS) {
        for host in list.split(',') {
            wanted.push(host.trim().to_string());
        }
    }
    let mut out: Vec<String> = Vec::new();
    for host in wanted {
        let is_known = out
            .iter()
            .any(|known| known.eq_ignore_ascii_case(host.as_str()));
        if !host.is_empty() && !is_known {
            out.push(host);
        }
    }
    out
}
