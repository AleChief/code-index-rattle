//! Общая основа порта: типы разбора, индекс, SHA-256, номера строк.
//!
//! Имена и смысл полей повторяют `code-index-core` (parser/types.rs, storage/models.rs).

mod cache;
pub mod form_bin;
pub mod hash;
pub mod index;
pub mod info;
pub mod lines;
pub mod marks;
pub mod paths;
pub mod rows;
pub mod segment;
pub mod types;
