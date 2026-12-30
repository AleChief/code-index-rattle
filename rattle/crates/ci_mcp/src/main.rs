//! Сервер MCP и командная строка порта.
//!
//! В stdout идёт только протокол или ответ команды, журнал — в stderr и в файл рядом с
//! `daemon.toml`.

mod answers;
mod bodies;
mod chat;
mod chores;
mod cli;
mod commands;
mod control;
mod dedup;
mod diagnostics;
mod enrich;
mod federate;
mod fields;
mod greeting;
mod headers;
mod http;
mod input;
mod peers;
mod protocol;
mod records;
mod reload;
mod repos;
mod rpc;
mod schema;
mod selector;
mod serve;
mod sessions;
mod sets;
mod settings;
mod stdio;
mod tools;

use ci_daemon::log;
use ci_json::Json;
use cli::{Outcome, Parsed};
use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::Arc;
use tools::Tools;

/// Версия порта, та же, что в Cargo.toml.
pub const VERSION: &str = "0.1.0";
/// Версия оригинала, с которой сверялся порт.
pub use ci_tools::VERSION as ORIGINAL_VERSION;

fn main() -> ExitCode {
    let mut arguments: Vec<String> = Vec::new();
    for argument in std::env::args_os().skip(1) {
        match argument.into_string() {
            Ok(text) => arguments.push(text),
            Err(_) => return complain("error: аргумент командной строки не в UTF-8\n", 2),
        }
    }
    let version = format!("{VERSION} (перенос code-index {ORIGINAL_VERSION})");
    let command = match cli::parse(arguments.as_slice(), version.as_str()) {
        Outcome::Run(command) => command,
        Outcome::Print(text) => return print(text.as_str()),
        // Свои параметры `enrich` у оригинала разбирает сам и отказывает с кодом 1.
        Outcome::Refuse(text)
            if arguments
                .first()
                .is_some_and(|name| name.as_str() == "enrich") =>
        {
            return complain(format!("Error: {text}").as_str(), 1);
        }
        Outcome::Refuse(text) => return complain(text.as_str(), 2),
    };
    match run(&command) {
        Ok(code) => code,
        Err(message) => complain(format!("Error: {message}\n").as_str(), 1),
    }
}

/// Пишет в stderr без отметок журнала: так отвечают команды, а не долгие программы.
fn complain(text: &str, code: u8) -> ExitCode {
    let _ = io::stderr().lock().write_all(text.as_bytes());
    ExitCode::from(code)
}

/// Пишет в stdout; закрытый stdout — код ошибки, а не паника, как у `print!`.
fn print(text: &str) -> ExitCode {
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

fn run(command: &Parsed) -> Result<ExitCode, String> {
    match command.name.as_str() {
        "serve" => {
            serve::run(command)?;
            Ok(ExitCode::SUCCESS)
        }
        "call" => call(command),
        "enrich" => {
            let _ = log::start(None, log::DEFAULT_LEVEL);
            Ok(print(enrich::run(command)?.as_str()))
        }
        "daemon run" => {
            ci_daemon::runner::run(ORIGINAL_VERSION)?;
            Ok(ExitCode::SUCCESS)
        }
        "daemon start" => control::start(),
        "daemon status" => control::status(command.has("json")),
        "daemon reload" => control::reload(),
        "daemon stop" => control::stop(),
        _ => {
            // Команда отвечает в stdout, а в stderr — только о том, что пошло не так.
            let _ = log::start(None, "warn");
            Ok(print(commands::run(command)?.as_str()))
        }
    }
}

/// Один вызов инструмента: первое построение индекса ждёт до конца.
fn call(command: &Parsed) -> Result<ExitCode, String> {
    let _ = log::start(None, "warn");
    let text = match command.word(1) {
        "" => "{}",
        text => text,
    };
    let arguments = match Json::parse(text) {
        Ok(value) => value,
        Err(error) => return Err(format!("аргументы инструмента: {}", error.describe(text))),
    };
    if arguments.as_object().is_none() {
        return Err("аргументы инструмента: нужен объект JSON".to_string());
    }
    let plan = settings::single(command.all("path").as_slice(), command.get("config"))?;
    let tools = Arc::new(Tools::open(plan.places.as_slice(), plan.settings, true)?);
    let answer = tools.call(command.word(0), Some(&arguments), None);
    tools.finish();
    match answer {
        Ok(answer) => {
            let code = print(format!("{}\n", answer.text).as_str());
            Ok(if answer.is_error {
                ExitCode::FAILURE
            } else {
                code
            })
        }
        Err(error) => Err(format!("{}: {}", error.code, error.message)),
    }
}
