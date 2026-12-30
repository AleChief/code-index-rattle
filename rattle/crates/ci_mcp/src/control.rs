//! Команды `daemon start`, `status`, `reload`, `stop`.

use crate::cli::PROGRAM;
use crate::print;
use ci_config::home;
use ci_daemon::client::DaemonClient;
use ci_daemon::pretty;
use std::io::{self, Write};
use std::process::ExitCode;

/// Порт процессов не запускает, поэтому команда говорит, что запустить.
pub fn start() -> Result<ExitCode, String> {
    let folder = home::directory()?;
    if let Ok(health) = DaemonClient::new().health() {
        return Ok(print(
            format!("Демон уже запущен (PID {}).\n", health.pid).as_str(),
        ));
    }
    Err(format!(
        "порт не умеет запускать процессы, поэтому демон в фоне запускает система.\n\n\
         Сейчас, до выхода из системы:\n    \
         CODE_INDEX_HOME='{folder}' nohup {PROGRAM} daemon run >/dev/null 2>&1 &\n\n\
         Постоянно — служба, которая выполняет `{PROGRAM} daemon run` с той же переменной \
         CODE_INDEX_HOME: systemd в Linux (готовые юниты — rattle/deploy/systemd), launchd \
         (KeepAlive) в macOS.\n\n\
         Проверить: {PROGRAM} daemon status"
    ))
}

pub fn status(is_json: bool) -> Result<ExitCode, String> {
    match DaemonClient::new().health() {
        Ok(health) => Ok(print(
            if is_json {
                format!("{}\n", pretty::print(&health.to_json()))
            } else {
                health.describe()
            }
            .as_str(),
        )),
        Err(message) => {
            let text = format!("Демон недоступен: {message}\n");
            let _ = io::stderr().lock().write_all(text.as_bytes());
            Ok(ExitCode::FAILURE)
        }
    }
}

pub fn reload() -> Result<ExitCode, String> {
    let answer = DaemonClient::new().reload()?;
    Ok(print(format!("{}\n", pretty::print(&answer)).as_str()))
}

pub fn stop() -> Result<ExitCode, String> {
    let answer = DaemonClient::new().stop()?;
    Ok(print(format!("{}\n", pretty::print(&answer)).as_str()))
}
