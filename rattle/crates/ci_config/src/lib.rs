//! Настройки: `daemon.toml`, `serve.toml`, папка состояния, алиасы и белые списки.
//!
//! Файлы разбираются с теми же проверками и текстами ошибок, что у оригинала:
//! `read` даёт чтение полей с проверкой типов, `daemon` и `serve` описывают файлы.

pub mod daemon;
pub mod home;
pub mod language;
mod read;
pub mod repos;
pub mod serve;
pub mod whitelist;

pub use daemon::DaemonConfig;
pub use serve::ServeConfig;
