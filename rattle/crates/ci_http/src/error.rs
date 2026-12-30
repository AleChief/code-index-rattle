//! Ошибки обмена.

use std::fmt;
use std::io;

#[derive(Debug, Clone, PartialEq)]
pub enum HttpError {
    /// Не удалось соединиться: адрес не найден, соединение отклонено.
    Connect(String),
    /// Истекло время ожидания.
    Timeout,
    /// Другая сторона закрыла соединение раньше времени.
    Closed,
    /// Тело длиннее разрешённого числа байтов.
    TooLarge(usize),
    /// Сообщение нарушает протокол.
    Protocol(Refusal),
    /// Свой запрос или ответ нельзя отправить: неверный адрес или заголовок.
    Usage(String),
    /// Прочая ошибка сокета.
    Io(String),
}

/// Почему сообщение отклонено и каким статусом на него отвечает сервер.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub status: u16,
    pub text: &'static str,
}

/// Отказ в разборе запроса со статусом 400.
pub(crate) fn bad(text: &'static str) -> Refusal {
    Refusal { status: 400, text }
}

pub(crate) fn refused(refusal: Refusal) -> HttpError {
    HttpError::Protocol(refusal)
}

impl HttpError {
    /// Статус, которым сервер отвечает, если обработчик вернул эту ошибку до ответа.
    pub fn status(&self) -> u16 {
        match self {
            HttpError::Protocol(refusal) => refusal.status,
            HttpError::TooLarge(_) => 413,
            HttpError::Timeout => 408,
            HttpError::Closed => 400,
            HttpError::Connect(_) | HttpError::Usage(_) | HttpError::Io(_) => 500,
        }
    }
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HttpError::Connect(text) => write!(f, "не удалось соединиться: {}", text),
            HttpError::Timeout => write!(f, "истекло время ожидания"),
            HttpError::Closed => write!(f, "соединение закрыто другой стороной"),
            HttpError::TooLarge(limit) => write!(f, "тело длиннее {} байт", limit),
            HttpError::Protocol(refusal) => write!(f, "нарушен протокол HTTP: {}", refusal.text),
            HttpError::Usage(text) => write!(f, "неверный запрос или ответ: {}", text),
            HttpError::Io(text) => write!(f, "ошибка сокета: {}", text),
        }
    }
}

/// Ошибка чтения или записи сокета.
pub(crate) fn socket_error(error: &io::Error) -> HttpError {
    match error.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => HttpError::Timeout,
        io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::BrokenPipe
        | io::ErrorKind::NotConnected
        | io::ErrorKind::UnexpectedEof => HttpError::Closed,
        _ => HttpError::Io(error.to_string()),
    }
}
