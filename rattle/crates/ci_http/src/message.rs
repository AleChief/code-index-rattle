//! Запрос и ответ, как их видит обработчик.

use crate::error::HttpError;
use crate::head::RequestHead;
use crate::headers::{Headers, is_token, is_value};
use crate::uri::query_pairs;
use std::net::{IpAddr, SocketAddr};
use std::time::{SystemTime, UNIX_EPOCH};

/// Запрос без тела: тело читают через `Exchange`.
#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    /// Адрес, как он стоит в стартовой строке.
    pub target: String,
    /// Путь без раскодирования `%XX`.
    pub path: String,
    /// Часть после `?`.
    pub query: String,
    /// Хост из адреса вида `http://хост/путь`; обычно пуст.
    pub authority: String,
    pub headers: Headers,
    pub peer: SocketAddr,
}

impl Request {
    pub(crate) fn new(head: RequestHead, peer: SocketAddr) -> Request {
        Request {
            method: head.method,
            target: head.target,
            path: head.uri.path,
            query: head.uri.query,
            authority: head.uri.authority,
            headers: head.headers,
            peer,
        }
    }

    /// Адрес клиента. IPv4 внутри IPv6 (`::ffff:127.0.0.1`) приводится к IPv4.
    pub fn peer_ip(&self) -> IpAddr {
        if let IpAddr::V6(address) = self.peer.ip() {
            if let Some(inner) = address.to_ipv4_mapped() {
                return IpAddr::V4(inner);
            }
        }
        self.peer.ip()
    }

    /// Первый параметр запроса с этим именем, уже раскодированный.
    pub fn parameter(&self, name: &str) -> Option<String> {
        for (known, value) in query_pairs(self.query.as_str()) {
            if known.as_str() == name {
                return Some(value);
            }
        }
        None
    }
}

/// Ответ целиком. `Content-Length`, `Connection` и `Date` сервер пишет сам.
#[derive(Debug, Clone, PartialEq)]
pub struct Response {
    pub status: u16,
    pub headers: Headers,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16) -> Response {
        Response {
            status,
            headers: Headers::new(),
            body: Vec::new(),
        }
    }

    pub fn json(status: u16, body: String) -> Response {
        let mut response = Response::new(status);
        response.headers.push("content-type", "application/json");
        response.body = body.into_bytes();
        response
    }

    pub fn text(status: u16, body: &str) -> Response {
        let mut response = Response::new(status);
        response
            .headers
            .push("content-type", "text/plain; charset=utf-8");
        response.body = body.as_bytes().to_vec();
        response
    }

    pub fn with_header(mut self, name: &str, value: &str) -> Response {
        self.headers.push(name, value);
        self
    }
}

/// Бывает ли тело у ответа с таким статусом.
pub(crate) fn has_body(status: u16) -> bool {
    status >= 200 && status != 204 && status != 304
}

/// Дописывает заголовки. Длину тела и судьбу соединения решает сам обмен, поэтому
/// задавать их нельзя: ошибка в них сбила бы границы сообщений.
pub(crate) fn push_headers(out: &mut Vec<u8>, headers: &Headers) -> Result<(), HttpError> {
    for (name, value) in &headers.list {
        if !is_token(name.as_bytes()) || !is_value(value.as_bytes()) {
            return Err(HttpError::Usage(format!(
                "недопустимый заголовок {:?}",
                name
            )));
        }
        for own in ["content-length", "transfer-encoding", "connection"] {
            if name.as_str().eq_ignore_ascii_case(own) {
                return Err(HttpError::Usage(format!(
                    "заголовок {} задавать нельзя",
                    own
                )));
            }
        }
        push_header(out, name.as_str(), value.as_str());
    }
    Ok(())
}

pub(crate) fn push_header(out: &mut Vec<u8>, name: &str, value: &str) {
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(b": ");
    out.extend_from_slice(value.as_bytes());
    out.extend_from_slice(b"\r\n");
}

/// Пояснение к статусу.
pub fn reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        203 => "Non Authoritative Information",
        204 => "No Content",
        205 => "Reset Content",
        206 => "Partial Content",
        300 => "Multiple Choices",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        406 => "Not Acceptable",
        407 => "Proxy Authentication Required",
        408 => "Request Timeout",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        412 => "Precondition Failed",
        413 => "Payload Too Large",
        414 => "URI Too Long",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        417 => "Expectation Failed",
        421 => "Misdirected Request",
        422 => "Unprocessable Entity",
        425 => "Too Early",
        426 => "Upgrade Required",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        501 => "Not Implemented",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        505 => "HTTP Version Not Supported",
        _ => "",
    }
}

/// Нынешнее время для заголовка `Date`: `Sun, 06 Nov 1994 08:49:37 GMT`.
pub(crate) fn date_now() -> String {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(time) => http_date(time.as_secs()),
        Err(_) => http_date(0),
    }
}

/// Секунды с начала 1970 года в виде, который требует HTTP.
pub fn http_date(seconds: u64) -> String {
    const WEEK: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    // Дальше 9999 года запись не влезла бы в четыре цифры.
    let seconds = seconds.min(253_402_300_799);
    let days = seconds / 86400;
    // Счёт от 1 марта 0000 года: високосный день стоит в конце года.
    let shifted = days + 719_468;
    let era = shifted / 146_097;
    let day_of_era = shifted % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = (month_from_march + 2) % 12;
    let mut year = year_of_era + era * 400;
    if month < 2 {
        year += 1;
    }
    format!(
        "{}, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        WEEK[(days % 7) as usize],
        day,
        MONTHS[month as usize],
        year,
        seconds / 3600 % 24,
        seconds / 60 % 60,
        seconds % 60,
    )
}
