//! Ответы JSON-RPC 2.0. Порядок полей — как у оригинала.

use crate::fields::field;
use ci_json::Json;

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const HEADER_MISMATCH: i64 = -32020;
pub const UNSUPPORTED_VERSION: i64 = -32022;

#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub data: Option<Json>,
}

impl RpcError {
    pub fn new(code: i64, message: String) -> RpcError {
        RpcError {
            code,
            message,
            data: None,
        }
    }
    pub fn invalid_params(message: String) -> RpcError {
        RpcError::new(INVALID_PARAMS, message)
    }
}

pub fn result(id: Json, value: Json) -> String {
    let fields = vec![
        field("jsonrpc", Json::text("2.0")),
        field("id", id),
        field("result", value),
    ];
    Json::Object(fields).to_text()
}

/// `id` нет, если запрос не удалось разобрать: оригинал тогда опускает поле.
pub fn error(id: Option<Json>, error: RpcError) -> String {
    let mut fields = vec![field("jsonrpc", Json::text("2.0"))];
    if let Some(id) = id {
        fields.push(field("id", id));
    }
    let mut body = vec![
        field("code", Json::Int(error.code)),
        field("message", Json::String(error.message)),
    ];
    if let Some(data) = error.data {
        body.push(field("data", data));
    }
    fields.push(field("error", Json::Object(body)));
    Json::Object(fields).to_text()
}
