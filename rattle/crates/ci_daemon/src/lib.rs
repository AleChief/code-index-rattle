//! Фоновое обновление индексов и всё, чем демон делится с сервером MCP.
//!
//! * `keeper` пишет индекс папки, `follower` читает его в другом процессе, `changes` —
//!   формат файла изменений между ними;
//! * `worker` следит за одной папкой, `runner` держит по потоку на папку и выполняет команды;
//! * `state`, `ipc`, `server`, `client` — состояние папок и локальный HTTP;
//! * `extra` — единственное место, где к репозиторию добавляются инструменты языка (1С).

pub mod budget;
pub mod changes;
pub mod client;
pub mod clock;
pub mod extra;
pub mod follower;
pub mod human;
pub mod ipc;
pub mod keeper;
pub mod languages;
pub mod lock;
pub mod log;
pub mod marks;
pub mod pretty;
pub mod runner;
mod server;
pub mod signal;
pub mod state;
pub mod targets;
pub mod unread;
mod worker;
