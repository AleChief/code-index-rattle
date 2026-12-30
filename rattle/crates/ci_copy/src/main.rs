//! Копия проекта вместе с готовым индексом: перенос `code-index-copy`.
//!
//! Ход работы — в stderr, в stdout одна строка JSON. Программа git не нужна.

mod changed;
mod checkout;
mod cli;
mod configs;
mod convert;
mod database;
mod encode;
mod files;
mod gitfiles;
mod ident;
mod lfs;
mod paths;
mod report;
mod source;
mod sparse;
mod staging;
mod steps;
mod stop;
mod tree;
mod worktree;

use cli::{Cli, Outcome};
use report::{ErrorInfo, ExitKind, Report};
use std::io::{self, Write};
use std::process::ExitCode;
use std::time::Instant;
use steps::Failure;

/// Версия порта, та же, что в Cargo.toml.
pub const VERSION: &str = "0.1.0";
/// Версия оригинала, с которой сверялся порт.
pub const ORIGINAL_VERSION: &str = "1.29.1";

fn main() -> ExitCode {
    // До первого потока: дальше сигналы уже не подписать.
    ci_signal::catch();
    let started = Instant::now();
    let mut arguments: Vec<String> = Vec::new();
    for argument in std::env::args_os().skip(1) {
        match argument.into_string() {
            Ok(text) => arguments.push(text),
            Err(_) => return refuse("error: аргумент командной строки не в UTF-8\n"),
        }
    }
    match cli::parse(arguments.as_slice()) {
        Outcome::Run(cli) => run(&cli, started),
        Outcome::Print(text) => {
            print(text.as_str());
            ExitCode::SUCCESS
        }
        Outcome::Refuse(message) => refuse(message.as_str()),
    }
}

fn print(text: &str) {
    let mut out = io::stdout().lock();
    let _ = out.write_all(text.as_bytes());
    let _ = out.flush();
}

/// Отказ до начала работы: каталогов в отчёте ещё нет.
fn refuse(message: &str) -> ExitCode {
    eprintln!("{message}");
    let report = Report {
        mode: "copy",
        error: Some(ErrorInfo {
            stage: "args".to_string(),
            message: message.to_string(),
        }),
        ..Report::default()
    };
    print(format!("{}\n", report.to_text()).as_str());
    ExitCode::from(ExitKind::Args as u8)
}

fn is_label(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|byte: u8| byte.is_ascii_alphanumeric() || b"_.+-".contains(&byte))
}

/// Первый из алиаса и языка, который не годится для конфигурации.
fn invalid_label(cli: &Cli) -> Option<&str> {
    for label in [&cli.alias, &cli.language] {
        if let Some(label) = label {
            if !is_label(label.as_str()) {
                return Some(label.as_str());
            }
        }
    }
    None
}

fn run(cli: &Cli, started: Instant) -> ExitCode {
    let mut report = Report {
        source: cli.source.clone(),
        dest: cli.dest.clone(),
        mode: if cli.worktree { "worktree" } else { "copy" },
        index_home: cli.index_home.clone(),
        ..Report::default()
    };
    let result = match invalid_label(cli) {
        Some(label) => Err(Failure {
            kind: ExitKind::Args,
            stage: "args",
            message: format!("недопустимый алиас или язык: {label}"),
        }),
        None => steps::execute(cli, &mut report),
    };
    let mut code = ExitCode::SUCCESS;
    if let Err(failure) = result {
        eprintln!("{}", failure.message);
        // Код прерванной программы — как у оболочки: 128 и номер сигнала.
        code = match ci_signal::caught() {
            Some(number) => ExitCode::from((128 + number) as u8),
            None => ExitCode::from(failure.kind as u8),
        };
        report.error = Some(ErrorInfo {
            stage: failure.stage.to_string(),
            message: failure.message,
        });
    }
    report.timings.total = started.elapsed().as_millis();
    print(format!("{}\n", report.to_text()).as_str());
    code
}
