//! Команда `serve`: настройки, репозитории и транспорт.

use crate::chores::{Chores, Clients};
use crate::cli::Parsed;
use crate::http::{self, Site};
use crate::reload::Reloader;
use crate::settings::{self, Plan, Settings};
use crate::stdio::{self, Output};
use crate::tools::Tools;
use ci_config::home;
use ci_daemon::log;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub fn run(command: &Parsed) -> Result<(), String> {
    start_journal();
    let transport = command.get("transport").unwrap_or("stdio");
    let paths = command.all("path");
    let federation = settings::federation_file(transport, &paths, command.get("serve-config"))?;
    let plan = match &federation {
        Some(file) => settings::federated(file.as_str(), command.get("config"))?,
        None => settings::single(&paths, command.get("config"))?,
    };
    tell(&plan.settings);
    if transport != "stdio" && transport != "http" {
        return Err(format!(
            "Транспорт '{transport}' не поддерживается. Используйте 'stdio' или 'http'."
        ));
    }
    let tools = Arc::new(Tools::open(
        plan.places.as_slice(),
        plan.settings.clone(),
        false,
    )?);
    let outcome = if transport == "http" {
        serve_http(command, &plan, &tools)
    } else {
        serve_stdio(&plan, &tools)
    };
    tools.finish();
    outcome
}

fn announce(transport: &str, tools: &Tools) {
    log::info(format!(
        "MCP read-only ({transport}), репо: {:?}",
        tools.aliases()
    ));
}

fn serve_stdio(plan: &Plan, tools: &Arc<Tools>) -> Result<(), String> {
    announce("stdio", tools);
    let output = Arc::new(Output::new());
    let chores = start_chores(plan, tools, Clients::Stdio(output.clone()));
    let outcome = stdio::run(tools, &output);
    chores.is_stopping.store(true, Ordering::Relaxed);
    outcome
}

fn serve_http(command: &Parsed, plan: &Plan, tools: &Arc<Tools>) -> Result<(), String> {
    let mut hosts = Vec::new();
    let mut reloader = None;
    let mut host = "127.0.0.1".to_string();
    if let Some(federation) = &plan.federation {
        host = federation.config.me.ip.clone();
        hosts = federation.config.me.allowed_hosts.clone();
        let daemon_file = plan.config_file.as_deref().unwrap_or("");
        reloader = Some(Reloader::new(federation, daemon_file));
    }
    if let Some(given) = command.get("host") {
        host = given.to_string();
    }
    let port = match command.number("port") {
        Some(port) => u16::try_from(port).unwrap_or(0),
        None => 0,
    };
    let server = http::bind(host.as_str(), port)?;
    let hosts = settings::allowed_hosts(host.as_str(), &hosts);
    let site = Arc::new(Site::new(tools.clone(), hosts, reloader)?);
    announce("http", tools);
    let chores = start_chores(plan, tools, Clients::Http(site.clone()));
    log::info(format!("MCP HTTP слушает http://{}/mcp", server.address()));
    server.run(site, http::handle);
    chores.is_stopping.store(true, Ordering::Relaxed);
    Ok(())
}

fn start_chores(plan: &Plan, tools: &Arc<Tools>, clients: Clients) -> Arc<Chores> {
    let mut config_files = Vec::new();
    if let Some(federation) = &plan.federation {
        config_files.push(federation.file.clone());
    }
    if let Some(file) = &plan.config_file {
        config_files.push(file.clone());
    }
    let chores = Arc::new(Chores {
        tools: tools.clone(),
        clients,
        config_files,
        is_stopping: AtomicBool::new(false),
    });
    let own = chores.clone();
    let spawned = std::thread::Builder::new()
        .name("chores".to_string())
        .spawn(move || own.run());
    if let Err(error) = spawned {
        log::warn(format!(
            "правки настроек замечаться не будут, поток не создан: {error}"
        ));
    }
    chores
}

/// Журнал сервера лежит рядом с `daemon.toml`; без `CODE_INDEX_HOME` он только в stderr.
fn start_journal() {
    let file = home::serve_log().ok();
    if let Err(message) = log::start(file.as_deref(), log::DEFAULT_LEVEL) {
        log::warn(message);
    }
}

/// Рассказывает журналу о настройках, которые меняют ответы.
fn tell(settings: &Settings) {
    if settings.allowed_tools.is_empty() {
        log::info("[tools].enabled пуст — whitelist выключен, все tools доступны".to_string());
    } else {
        log::info(format!(
            "[tools].enabled: доступны только {:?}",
            settings.allowed_tools
        ));
    }
    if !settings.mass_mode_tools.is_empty() {
        log::info(format!(
            "[mcp].mass_mode_tools: массовый режим у {:?}",
            settings.mass_mode_tools
        ));
    }
    if settings.dedup_enabled {
        log::info(
            "[mcp].dedup_enabled = true — сессионный отсев повторной выдачи включён".to_string(),
        );
    }
    match &settings.default_repo {
        Some(alias) => log::info(format!("[mcp].default_repo = {alias}")),
        None => log::info(
            "[mcp].default_repo не задан — вызов без `repo` возможен только при единственном \
             репозитории"
                .to_string(),
        ),
    }
    match settings.tool_timeout {
        Some(time) => log::info(format!(
            "[mcp].tool_timeout_sec = {} — предел времени одного вызова инструмента",
            time.as_secs()
        )),
        None => {
            log::info("[mcp].tool_timeout_sec = 0 — предел времени вызова выключен".to_string())
        }
    }
}
