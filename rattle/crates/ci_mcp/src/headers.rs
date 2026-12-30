//! Проверка заголовков MCP против тела запроса: версия протокола, имя метода и инструмента.

use crate::fields::field;
use crate::protocol::{self, INLINE_VERSION, Message, Meta, Request};
use crate::rpc::{self, RpcError};
use ci_http::{Headers, Response};
use ci_json::Json;

pub const VERSION: &str = "mcp-protocol-version";
pub const SESSION: &str = "mcp-session-id";
const METHOD: &str = "Mcp-Method";
const NAME: &str = "Mcp-Name";
/// Версия у запроса без заголовка.
const ASSUMED_VERSION: &str = "2025-03-26";

/// Значение заголовка, если в нём только видимые знаки ASCII.
pub fn text_of<'a>(headers: &'a Headers, name: &str) -> Option<&'a str> {
    let value = headers.get(name)?;
    if is_visible(value) { Some(value) } else { None }
}

fn is_visible(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| byte == b'\t' || (32..127).contains(&byte))
}

/// Ответ без `Content-Type`: так отказывает `rmcp`.
pub fn plain(status: u16, text: &str) -> Response {
    let mut response = Response::new(status);
    response.body = text.as_bytes().to_vec();
    response
}

fn json_error(id: Option<&Json>, code: i64, message: String) -> Response {
    let text = rpc::error(id.cloned(), RpcError::new(code, message));
    Response::json(400, text)
}

fn mismatch(id: Option<&Json>, message: String) -> Response {
    json_error(id, rpc::HEADER_MISMATCH, message)
}

/// Знакома ли версия из заголовка. `allows_any` — версию назвал сам запрос, и о незнакомой
/// скажет ответ на него.
pub fn check_version(headers: &Headers, allows_any: bool) -> Result<(), Response> {
    let Some(value) = headers.get(VERSION) else {
        return Ok(());
    };
    if !is_visible(value) {
        return Err(plain(
            400,
            "Bad Request: Invalid MCP-Protocol-Version header encoding",
        ));
    }
    if allows_any || value == INLINE_VERSION || protocol::is_session_version(value) {
        return Ok(());
    }
    Err(plain(
        400,
        format!("Bad Request: Unsupported MCP-Protocol-Version: {value}").as_str(),
    ))
}

/// Проверяет версию и говорит, нужна ли запросу сессия.
pub fn needs_session(headers: &Headers, message: Option<&Message>) -> Result<bool, Response> {
    let mut own_version = None;
    let mut is_complete = false;
    if let Some(Message::Request { meta, .. }) = message {
        own_version = meta.version.as_deref();
        is_complete = protocol::missing_metadata(meta).is_empty();
    }
    check_version(headers, own_version.is_some())?;
    if let Some(Message::Request {
        id, request, meta, ..
    }) = message
    {
        if let Request::Initialize { version } = request {
            check_initialize(headers, id, version.as_str())?;
            return Ok(true);
        }
        check_meta(headers, id, request, meta)?;
    }
    let version = match own_version {
        Some(version) => version,
        None => text_of(headers, VERSION).unwrap_or(ASSUMED_VERSION),
    };
    Ok(!is_complete && version < INLINE_VERSION)
}

fn check_initialize(headers: &Headers, id: &Json, version: &str) -> Result<(), Response> {
    match headers.get(VERSION) {
        Some(header) if header != version => Err(json_error(
            Some(id),
            rpc::INVALID_REQUEST,
            format!(
                "Invalid Request: MCP-Protocol-Version header ({header}) does not match \
                 initialize params.protocolVersion ({version})"
            ),
        )),
        _ => Ok(()),
    }
}

fn check_meta(
    headers: &Headers,
    id: &Json,
    request: &Request,
    meta: &Meta,
) -> Result<(), Response> {
    let header = text_of(headers, VERSION);
    let Some(version) = &meta.version else {
        let needs_meta = match header {
            Some(header) => header >= INLINE_VERSION,
            None => false,
        };
        if needs_meta || *request == Request::Discover {
            return Err(json_error(
                Some(id),
                rpc::INVALID_PARAMS,
                format!(
                    "Invalid params: request _meta is missing or has malformed required fields: {}",
                    protocol::missing_metadata(meta).join(", ")
                ),
            ));
        }
        return Ok(());
    };
    match header {
        None => Err(mismatch(
            Some(id),
            "request _meta protocolVersion requires MCP-Protocol-Version header".to_string(),
        )),
        Some(header) if header != version.as_str() => Err(mismatch(
            Some(id),
            format!(
                "MCP-Protocol-Version header ({header}) does not match request _meta \
                 protocolVersion ({version})"
            ),
        )),
        Some(_) => Ok(()),
    }
}

/// Единственное значение заголовка.
fn single<'a>(headers: &'a Headers, name: &str) -> Result<Option<&'a str>, String> {
    let values = headers.all(name.to_ascii_lowercase().as_str());
    match values.as_slice() {
        [] => Ok(None),
        [value] if is_visible(value) => Ok(Some(value)),
        [_] => Err(format!("{name} header contains invalid characters")),
        _ => Err(format!("duplicate {name} header")),
    }
}

/// `Mcp-Method` и `Mcp-Name`: с версии 2026-07-28 они обязательны и повторяют тело.
pub fn check_standard(headers: &Headers, body: &Json, message: &Message) -> Result<(), Response> {
    let is_required = match text_of(headers, VERSION) {
        Some(version) => version >= INLINE_VERSION,
        None => false,
    };
    if !is_required {
        return Ok(());
    }
    let id = match message {
        Message::Request {
            id,
            request: Request::Initialize { .. },
            ..
        } => return check_handshake(headers, id),
        Message::Request { id, .. } => Some(id),
        Message::Notification => None,
        _ => return Ok(()),
    };
    check_names(headers, body).map_err(|reason| mismatch(id, reason))
}

/// У `initialize` заголовок необязателен, но спорить с телом не может.
fn check_handshake(headers: &Headers, id: &Json) -> Result<(), Response> {
    let values = headers.all("mcp-method");
    match values.as_slice() {
        [] | ["initialize"] => Ok(()),
        [other] => Err(mismatch(
            Some(id),
            format!("Mcp-Method header `{other}` does not match body method `initialize`"),
        )),
        _ => Err(mismatch(
            Some(id),
            "multiple Mcp-Method header values supplied; initialize requires exactly one"
                .to_string(),
        )),
    }
}

fn check_names(headers: &Headers, body: &Json) -> Result<(), String> {
    let method = body.get("method").and_then(Json::as_str).unwrap_or("");
    match single(headers, METHOD)? {
        None => return Err("missing required Mcp-Method header".to_string()),
        Some(value) if value != method => {
            return Err(format!(
                "Mcp-Method header `{value}` does not match body method `{method}`"
            ));
        }
        Some(_) => {}
    }
    let key = match method {
        "tools/call" | "prompts/get" => "name",
        "resources/read" | "resources/subscribe" | "resources/unsubscribe" => "uri",
        "tasks/get" | "tasks/update" | "tasks/cancel" => "taskId",
        _ => return Ok(()),
    };
    let expected = match body.get("params").and_then(|params| params.get(key)) {
        Some(Json::String(expected)) => expected.as_str(),
        _ => return Ok(()),
    };
    let Some(raw) = single(headers, NAME)? else {
        return Err(format!("missing required Mcp-Name header for `{method}`"));
    };
    let Some(value) = decode(raw) else {
        return Err("Mcp-Name header is not valid Base64".to_string());
    };
    if value != expected {
        return Err(format!(
            "Mcp-Name header `{value}` does not match body value `{expected}`"
        ));
    }
    Ok(())
}

/// Значение не из ASCII приходит как `=?base64?…?=`.
fn decode(value: &str) -> Option<String> {
    let inner = value
        .strip_prefix("=?base64?")
        .and_then(|rest| rest.strip_suffix("?="));
    match inner {
        Some(inner) => String::from_utf8(decode_base64(inner.as_bytes())?).ok(),
        None => Some(value.to_string()),
    }
}

fn digit(byte: u8) -> Option<u32> {
    let value = match byte {
        b'A'..=b'Z' => byte - b'A',
        b'a'..=b'z' => byte - b'a' + 26,
        b'0'..=b'9' => byte - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => return None,
    };
    Some(u32::from(value))
}

/// Строгий разбор: длина кратна четырём, лишние биты — нули.
fn decode_base64(text: &[u8]) -> Option<Vec<u8>> {
    if text.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let part = &text[at..at + 4];
        at += 4;
        let is_last = at == text.len();
        let padding = if is_last && part[3] == b'=' {
            if part[2] == b'=' { 2 } else { 1 }
        } else {
            0
        };
        let mut bits = 0;
        for (place, byte) in part.iter().enumerate() {
            let value = if place >= 4 - padding {
                0
            } else {
                digit(*byte)?
            };
            bits = bits << 6 | value;
        }
        let spare = match padding {
            0 => 0,
            1 => 0xff,
            _ => 0xffff,
        };
        if bits & spare != 0 {
            return None;
        }
        let bytes = [(bits >> 16) as u8, (bits >> 8) as u8, bits as u8];
        out.extend_from_slice(&bytes[..3 - padding]);
    }
    Some(out)
}

/// Статус ответа на запрос без сессии: ошибка в самом запросе видна уже по нему.
pub fn status_of(answer: &str, meta: &Meta) -> u16 {
    let code = match Json::parse(answer) {
        Ok(value) => value
            .get("error")
            .and_then(|error| error.get("code"))
            .and_then(Json::as_i64),
        Err(_) => None,
    };
    match code {
        Some(rpc::UNSUPPORTED_VERSION | rpc::HEADER_MISMATCH) => 400,
        Some(rpc::INVALID_PARAMS) if !protocol::missing_metadata(meta).is_empty() => 400,
        Some(rpc::METHOD_NOT_FOUND) => 404,
        _ => 200,
    }
}

/// Объект ответа служебного адреса.
pub fn object(fields: Vec<(&str, Json)>) -> Response {
    let mut out = Vec::new();
    for (name, value) in fields {
        out.push(field(name, value));
    }
    let mut out = Json::Object(out);
    out.sort_keys();
    Response::json(200, out.to_text())
}
