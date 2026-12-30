//! Разбор TOML 1.0 вместо крейта `toml`. Дата и время отдаются строкой.
//!
//! * [`parse`] — документ в [`Json`]; ошибки посимвольно такие же, как у `toml`;
//! * [`parse_table`] — то же с местом каждого значения, чтобы [`error_at`] могла
//!   указать на него в ошибке проверки;
//! * [`set_in_tables`] — правка файла с сохранением комментариев;
//! * [`to_text`] — запись документа.

mod edit;
mod error;
mod number;
mod parse;
mod print;
mod scan;
mod table;

pub use edit::{EditError, set_in_tables};
pub use error::error_at;
pub use print::to_text;
pub use table::{Field, Item, Table, Value};

use ci_json::Json;

/// Документ как объект; ключи идут в порядке появления.
///
/// Дата, `inf` и `nan` становятся строками.
///
/// # Ошибки
///
/// Сообщение с номером строки и столбца, самой строкой и указателем на место.
pub fn parse(text: &str) -> Result<Json, String> {
    Ok(parse_table(text)?.into_json())
}

/// Документ с местами ключей и значений.
///
/// # Ошибки
///
/// Те же, что у [`parse`].
pub fn parse_table(text: &str) -> Result<Table, String> {
    match parse::document(text) {
        Ok(table) => Ok(table),
        Err(fail) => Err(fail.describe(text)),
    }
}
