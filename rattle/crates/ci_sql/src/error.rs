//! Ошибка запроса.

use std::time::Instant;

/// Место ошибки не указывается (так SQLite сообщает, например, о таблицах).
pub const NO_OFFSET: usize = usize::MAX;

#[derive(Debug, Clone, PartialEq)]
pub enum SqlError {
    /// Запрос не разобран: текст SQLite и место в байтах.
    Prepare { message: String, at: usize },
    /// Запрос что-то меняет.
    Write,
    /// Ошибка во время выполнения.
    Run(String),
    /// Истёк срок.
    Timeout,
}

pub type Res<T> = Result<T, SqlError>;

pub fn prepare<T>(message: String, at: usize) -> Res<T> {
    Err(SqlError::Prepare { message, at })
}

pub fn run<T>(message: &str) -> Res<T> {
    Err(SqlError::Run(message.to_string()))
}

pub fn check_time(deadline: Option<Instant>) -> Res<()> {
    match deadline {
        Some(deadline) if Instant::now() >= deadline => Err(SqlError::Timeout),
        _ => Ok(()),
    }
}

/// Возможность SQLite, которой здесь нет.
pub fn unsupported<T>(what: &str, at: usize) -> Res<T> {
    prepare(format!("не поддержано в порте: {what}"), at)
}
