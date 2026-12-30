//! Перечитывание пары `serve.toml` и `daemon.toml` без перезапуска сервера.
//!
//! Применяется всё или ничего: при любой ошибке сервер работает с прежним списком.

use crate::fields::{field, texts};
use crate::settings::{self, Federation};
use crate::tools::{Difference, Tools};
use ci_config::daemon::{CapSection, McpSection};
use ci_config::serve::{self, Pool, ServeConfig};
use ci_config::{DaemonConfig, daemon, whitelist};
use ci_daemon::log;
use ci_json::Json;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

fn lock_of<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(error) => error.into_inner(),
    }
}

pub struct Reloader {
    serve_file: String,
    daemon_file: String,
    /// С чем сервер запущен: эти настройки меняет только перезапуск.
    ip: String,
    pool: Pool,
    mcp: McpSection,
    tools: Vec<String>,
    cap: CapSection,
    /// Адреса, которым открыт сервер.
    allowed: Mutex<Arc<Vec<IpAddr>>>,
    /// Сколько раз список репозиториев менялся. Замок пускает перечитывания по одному.
    generation: Mutex<u64>,
}

/// Почему настройки не применены и каким из них нужен перезапуск.
struct Failure {
    message: String,
    restart: Vec<String>,
}

fn plain(message: String) -> Failure {
    Failure {
        message,
        restart: Vec::new(),
    }
}

impl Reloader {
    pub fn new(federation: &Federation, daemon_file: &str) -> Reloader {
        let daemon = &federation.daemon;
        Reloader {
            serve_file: federation.file.clone(),
            daemon_file: daemon_file.to_string(),
            ip: federation.config.me.ip.trim().to_string(),
            pool: federation.config.pool.resolved(),
            mcp: daemon.mcp.clone(),
            tools: daemon.tools.clone(),
            cap: daemon.cap.clone(),
            allowed: Mutex::new(Arc::new(whitelist::build(&federation.config))),
            generation: Mutex::new(0),
        }
    }

    /// Адрес этой машины из `[me].ip`.
    pub fn ip(&self) -> &str {
        self.ip.as_str()
    }

    pub fn allowed(&self) -> Arc<Vec<IpAddr>> {
        lock_of(&self.allowed).clone()
    }

    fn allow(&self, list: Vec<IpAddr>) {
        *lock_of(&self.allowed) = Arc::new(list);
    }

    /// Перечитывает настройки и применяет их. `true` — изменился перечень инструментов.
    pub fn reload(&self, tools: &Tools) -> (Json, bool) {
        let mut generation = lock_of(&self.generation);
        let mut difference = Difference::default();
        let mut error = None;
        let mut restart = Vec::new();
        match self.apply(tools) {
            Ok((found, sections)) => {
                difference = found;
                restart = sections;
            }
            Err(failure) => {
                error = Some(failure.message);
                restart.extend(failure.restart);
            }
        }
        if !difference.is_empty() {
            *generation += 1;
        }
        if !restart.is_empty() {
            log::warn(format!(
                "правка этих настроек перечитыванием не применяется — нужен перезапуск serve: \
                 {restart:?}"
            ));
        }
        match &error {
            Some(message) => log::warn(format!("Конфигурация serve не перечитана: {message}")),
            None if difference.is_empty() => {
                log::info("Конфигурация serve перечитана без изменений".to_string())
            }
            None => log::info(format!(
                "Конфигурация serve перечитана: добавлены {:?}, удалены {:?}, изменены {:?}",
                difference.added, difference.removed, difference.changed
            )),
        }
        let result = Json::Object(vec![
            field("reloaded", Json::Bool(error.is_none())),
            field(
                "generation",
                Json::Int(i64::try_from(*generation).unwrap_or(i64::MAX)),
            ),
            field("added", texts(difference.added.as_slice())),
            field("removed", texts(difference.removed.as_slice())),
            field("changed", texts(difference.changed.as_slice())),
            field("restart_required", texts(restart.as_slice())),
            field(
                "error",
                match error {
                    Some(message) => Json::String(message),
                    None => Json::Null,
                },
            ),
            field("finished_at_unix", Json::Int(now())),
        ]);
        tools.set_reloaded(result.clone());
        (result, difference.is_catalog_new)
    }

    fn apply(&self, tools: &Tools) -> Result<(Difference, Vec<String>), Failure> {
        let serve = serve::load(self.serve_file.as_str()).map_err(plain)?;
        settings::warn_token(&serve);
        let daemon = daemon::load(self.daemon_file.as_str()).map_err(plain)?;
        if serve.me.ip.trim() != self.ip {
            return Err(Failure {
                message: "Изменение [me].ip требует перезапуска serve".to_string(),
                restart: vec!["[me].ip".to_string()],
            });
        }
        let missing = unpaired(&serve, &daemon);
        if !missing.is_empty() {
            return Err(plain(format!(
                "Локальные алиасы serve.toml без пары в daemon.toml: {}",
                missing.join(", ")
            )));
        }
        let restart = self.restart_only(&serve, &daemon);
        let old = self.allowed();
        let new = whitelist::build(&serve);
        // Пока список меняется, сервер открыт и прежним машинам, и новым.
        let mut both = old.as_ref().clone();
        for address in &new {
            if !both.contains(address) {
                both.push(*address);
            }
        }
        self.allow(both);
        let outcome = match settings::federated_places(&serve, &daemon) {
            Ok(places) => tools.replace(places.as_slice(), settings::languages_of(&daemon)),
            Err(message) => Err(message),
        };
        match outcome {
            Ok(difference) => {
                self.allow(new);
                if !difference.removed.is_empty() || !difference.changed.is_empty() {
                    tools.dedup.reset();
                }
                Ok((difference, restart))
            }
            Err(message) => {
                self.allow(old.as_ref().clone());
                Err(Failure { message, restart })
            }
        }
    }

    /// Изменённые секции, которые сервер читает только при запуске.
    fn restart_only(&self, serve: &ServeConfig, daemon: &DaemonConfig) -> Vec<String> {
        let mut out = Vec::new();
        for (name, is_same) in [
            ("[mcp]", daemon.mcp == self.mcp),
            ("[tools]", daemon.tools == self.tools),
            ("[cap]", daemon.cap == self.cap),
            ("[pool]", serve.pool.resolved() == self.pool),
        ] {
            if !is_same {
                out.push(name.to_string());
            }
        }
        out
    }
}

/// Свои репозитории `serve.toml`, для которых в `daemon.toml` нет папки.
fn unpaired(serve: &ServeConfig, daemon: &DaemonConfig) -> Vec<String> {
    let me = serve.me.ip.trim();
    let mut out = Vec::new();
    for entry in &serve.paths {
        let has_folder = daemon
            .paths
            .iter()
            .any(|path| path.effective_alias() == entry.alias);
        if entry.ip.trim() == me && !has_folder {
            out.push(entry.alias.clone());
        }
    }
    out
}

fn now() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(time) => i64::try_from(time.as_secs()).unwrap_or(i64::MAX),
        Err(_) => 0,
    }
}
