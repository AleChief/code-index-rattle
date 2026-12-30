//! Проверка `Host` и `Origin`: защита локального сервера от DNS rebinding.
//!
//! Страница чужого сайта может подменить адрес своего имени на 127.0.0.1 и слать
//! запросы сюда. Но браузер при этом честно пишет в `Host` и `Origin` чужое имя.
//! Правила, статусы и тексты — как у streamable HTTP в rmcp.

use crate::accept::is_visible;
use crate::message::{Request, Response};
use crate::uri::{Authority, parse_authority, parse_uri, split_authority};
use std::net::IpAddr;

#[derive(Debug, Clone)]
pub struct OriginRules {
    /// Хосты с портом или без; без порта подходит любой. Пустой список разрешает всё.
    pub allowed_hosts: Vec<String>,
    /// Источники: `https://хост`, `https://хост:порт`, `https://хост:*`, `null`.
    pub allowed_origins: Vec<String>,
    /// Проверять `Origin` и при пустом `allowed_origins`: тогда он всегда отклоняется.
    pub checks_empty_origins: bool,
}

impl OriginRules {
    /// Только этот компьютер; `Origin` не проверяется.
    pub fn local() -> OriginRules {
        let mut allowed_hosts = Vec::new();
        for host in ["localhost", "127.0.0.1", "::1"] {
            allowed_hosts.push(host.to_string());
        }
        OriginRules {
            allowed_hosts,
            allowed_origins: Vec::new(),
            checks_empty_origins: false,
        }
    }
}

/// Проверяет запрос; в ошибке — готовый ответ клиенту.
pub fn check_origin(request: &Request, rules: &OriginRules) -> Result<(), Response> {
    let host = request_host(request)?;
    if !is_host_allowed(&host, rules.allowed_hosts.as_slice()) {
        return Err(forbidden("Forbidden: Host header is not allowed"));
    }
    if rules.allowed_origins.is_empty() && !rules.checks_empty_origins {
        return Ok(());
    }
    let origin = match request.headers.get("origin") {
        Some(origin) => origin,
        None => return Ok(()),
    };
    if !is_visible(origin) {
        return Err(forbidden("Forbidden: Invalid Origin header encoding"));
    }
    let origin = match parse_origin(origin) {
        Some(origin) => origin,
        None => return Err(forbidden("Forbidden: Invalid Origin header")),
    };
    if !is_origin_allowed(&origin, rules.allowed_origins.as_slice()) {
        return Err(forbidden("Forbidden: Origin header is not allowed"));
    }
    Ok(())
}

/// Проверка строже, чем у rmcp: чужой `Origin` отклоняется и тогда, когда список источников
/// пуст. Свой — это страница того же хоста, что в `Host` или в `allowed_hosts`, с любым портом.
pub fn check_foreign(request: &Request, rules: &OriginRules) -> Result<(), Response> {
    let host = request_host(request)?;
    if !is_host_allowed(&host, rules.allowed_hosts.as_slice()) {
        return Err(forbidden("Forbidden: Host header is not allowed"));
    }
    refuse_foreign_origin(request, Some(&host), rules)
}

/// То же для служебных адресов. Их зовут другие узлы, у которых имени в списке нет, поэтому
/// `Host` с самим IP-адресом подходит: подменить можно имя сайта, а у адреса подменять
/// нечего. Запрос без `Host` браузер не пошлёт.
pub fn check_service(request: &Request, rules: &OriginRules) -> Result<(), Response> {
    if request.headers.get("host").is_none() && request.authority.is_empty() {
        return refuse_foreign_origin(request, None, rules);
    }
    let host = request_host(request)?;
    let is_address = host.host.parse::<IpAddr>().is_ok();
    if !is_address && !is_host_allowed(&host, rules.allowed_hosts.as_slice()) {
        return Err(forbidden("Forbidden: Host header is not allowed"));
    }
    refuse_foreign_origin(request, Some(&host), rules)
}

fn refuse_foreign_origin(
    request: &Request,
    host: Option<&Authority>,
    rules: &OriginRules,
) -> Result<(), Response> {
    let text = match request.headers.get("origin") {
        Some(text) => text,
        None => return Ok(()),
    };
    if !is_visible(text) {
        return Err(forbidden("Forbidden: Invalid Origin header encoding"));
    }
    let origin = match parse_origin(text) {
        Some(origin) => origin,
        None => return Err(forbidden("Forbidden: Invalid Origin header")),
    };
    let is_own = match &origin {
        Origin::Null => false,
        Origin::Site { host: its, .. } => {
            host.is_some_and(|host| host.host == its.host)
                || is_host_allowed(its, rules.allowed_hosts.as_slice())
        }
    };
    if !is_own && !is_origin_allowed(&origin, rules.allowed_origins.as_slice()) {
        return Err(forbidden("Forbidden: Origin header is not allowed"));
    }
    Ok(())
}

/// У оригинала этот ответ идёт без `Content-Type`.
fn forbidden(text: &str) -> Response {
    let mut response = Response::new(403);
    response.body = text.as_bytes().to_vec();
    response
}

fn request_host(request: &Request) -> Result<Authority, Response> {
    let authority = match request.headers.get("host") {
        Some(host) if !is_visible(host) => {
            return Err(Response::text(
                400,
                "Bad Request: Invalid Host header encoding",
            ));
        }
        Some(host) => match parse_authority(host) {
            Some(authority) => authority,
            None => return Err(Response::text(400, "Bad Request: Invalid Host header")),
        },
        None if request.authority.is_empty() => {
            return Err(Response::text(400, "Bad Request: missing Host header"));
        }
        None => split_authority(request.authority.as_str()),
    };
    Ok(normalize(authority.host.as_str(), authority.port))
}

/// Хост без скобок IPv6 и в нижнем регистре.
fn normalize(host: &str, port: Option<u16>) -> Authority {
    let bare = host.trim_matches('[').trim_matches(']');
    Authority {
        host: bare.to_ascii_lowercase(),
        port,
    }
}

fn is_host_allowed(host: &Authority, allowed_hosts: &[String]) -> bool {
    if allowed_hosts.is_empty() {
        return true;
    }
    for entry in allowed_hosts {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        // `::1` без скобок — не хост с портом, а сам адрес.
        let allowed = match parse_authority(entry) {
            Some(authority) => normalize(authority.host.as_str(), authority.port),
            None => normalize(entry, None),
        };
        if allowed.host == host.host && (allowed.port.is_none() || allowed.port == host.port) {
            return true;
        }
    }
    false
}

/// Источник из заголовка `Origin`.
#[derive(Debug, Clone, PartialEq)]
enum Origin {
    Null,
    Site { scheme: String, host: Authority },
}

fn parse_origin(text: &str) -> Option<Origin> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("null") {
        return Some(Origin::Null);
    }
    let uri = parse_uri(text)?;
    if uri.authority.is_empty() || !text.contains("://") {
        return None;
    }
    let authority = split_authority(uri.authority.as_str());
    Some(Origin::Site {
        scheme: uri.scheme.to_ascii_lowercase(),
        host: normalize(authority.host.as_str(), authority.port),
    })
}

/// Порт, который подразумевает схема, если он не указан.
fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" => Some(80),
        "https" => Some(443),
        _ => None,
    }
}

fn is_origin_allowed(origin: &Origin, allowed_origins: &[String]) -> bool {
    for entry in allowed_origins {
        if matches_origin(entry.trim(), origin) {
            return true;
        }
    }
    false
}

fn matches_origin(entry: &str, origin: &Origin) -> bool {
    let (base, has_any_port) = match entry.strip_suffix(":*") {
        Some(base) => (base, true),
        None => (entry, false),
    };
    let (scheme, host) = match (parse_origin(base), origin) {
        (Some(Origin::Null), Origin::Null) => return !has_any_port,
        (Some(Origin::Site { scheme, host }), Origin::Site { .. }) => (scheme, host),
        _ => return false,
    };
    // `https://хост:443:*` — ошибка в записи.
    if has_any_port && host.port.is_some() {
        return false;
    }
    match origin {
        Origin::Null => false,
        Origin::Site {
            scheme: its_scheme,
            host: its_host,
        } => {
            let is_port_allowed = match (host.port, its_host.port) {
                (None, _) => true,
                (Some(port), Some(its_port)) => port == its_port,
                (Some(port), None) => default_port(its_scheme.as_str()) == Some(port),
            };
            scheme == *its_scheme && host.host == its_host.host && is_port_allowed
        }
    }
}
