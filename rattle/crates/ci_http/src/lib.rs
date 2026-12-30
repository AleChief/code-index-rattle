//! HTTP/1.1 поверх std::net: сервер и клиент вместо axum и reqwest (без TLS).
//!
//! * [`Server`] принимает соединения и вызывает обработчик ([`Handler`]) в потоке
//!   соединения; обработчик читает тело и отвечает через [`Exchange`];
//! * [`Client`] шлёт запросы и держит запас соединений;
//! * [`check_origin`] проверяет `Host` и `Origin` по правилам rmcp, [`check_foreign`] и
//!   [`check_service`] отклоняют и чужой `Origin`;
//! * [`Event`] — события `text/event-stream`.

mod accept;
mod client;
mod error;
mod exchange;
mod head;
mod headers;
mod message;
mod origin;
mod server;
mod sse;
mod uri;
mod wire;

pub use accept::{accepts, has_content_type, is_quality_acceptable, split_unquoted};
pub use client::{Answer, Call, Client, ClientConfig, Incoming};
pub use error::{HttpError, Refusal};
pub use exchange::Exchange;
pub use headers::Headers;
pub use message::{Request, Response, http_date, reason};
pub use origin::{OriginRules, check_foreign, check_origin, check_service};
pub use server::{Config, Handler, Server, Stopper};
pub use sse::{Event, PING, event_stream_headers};
pub use uri::{percent_decode, percent_encode, query_pairs};
