//! Регулярные выражения (синтаксис крейта `regex`) и glob (`globset`) с линейным временем.

mod charset;
mod error;
mod exec;
pub mod glob;
mod needed;
mod program;
pub mod regex;
mod syntax;
mod unicode_tables;

pub use glob::{Glob, GlobSet};
pub use needed::{Piece, needed};
pub use regex::{Regex, Searcher, escape};
