//! Слова текстов и имён и их хранение в файле индекса.
//!
//! Нижний слой: `unicode` и `tokens` разбирают текст так, как это делает SQLite FTS5,
//! `pages` — файл из страниц с контрольными суммами, `dictionary` — упорядоченный словарь
//! в таком файле, `names` и `fulltext` — списки мест, где стоит имя или слово, `pieces` —
//! поиск слов по их части.

pub mod bytes;
pub mod dictionary;
pub mod fulltext;
pub mod names;
pub mod pages;
pub mod pieces;
mod tables;
pub mod tokens;
pub mod unicode;
