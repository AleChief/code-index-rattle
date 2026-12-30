//! Правка файла без потери комментариев и форматирования.

use crate::parse::document;
use crate::print::{push_key, push_string};
use crate::table::{Table, Value};

/// Почему правка не удалась.
#[derive(Debug, Clone, PartialEq)]
pub enum EditError {
    /// Текст — не TOML; внутри полное сообщение разбора.
    Syntax(String),
    /// В документе нет ключа с таким именем.
    NoList,
    /// Ключ есть, но это не массив таблиц `[[имя]]`.
    NotTables,
    /// На месте записываемого ключа стоит вложенная таблица.
    KeyIsTable,
}

/// Записывает строку `key = "value"` в первую из таблиц `[[list]]`, у которой строка
/// `by` равна `target`, и возвращает новый текст.
///
/// Новый ключ становится последней строкой таблицы, у прежнего меняется только
/// значение. Остальной текст не меняется. `Ok(None)` — подходящей таблицы нет.
///
/// # Ошибки
///
/// Текст не разбирается, `list` — не массив таблиц или `key` занят таблицей.
pub fn set_in_tables(
    text: &str,
    list: &str,
    by: &str,
    target: &str,
    key: &str,
    value: &str,
) -> Result<Option<String>, EditError> {
    let root = match document(text) {
        Ok(root) => root,
        Err(fail) => return Err(EditError::Syntax(fail.describe(text))),
    };
    let tables = match root.get(list) {
        Some(field) => match &field.item.value {
            Value::Tables(tables) => tables,
            _ => return Err(EditError::NotTables),
        },
        None => return Err(EditError::NoList),
    };
    for table in tables {
        if is_match(table, by, target) {
            return set_text(text, table, key, value).map(Some);
        }
    }
    Ok(None)
}

fn is_match(table: &Table, by: &str, target: &str) -> bool {
    match table.get(by) {
        Some(field) => match &field.item.value {
            Value::Text(text) => text.as_str() == target,
            _ => false,
        },
        None => false,
    }
}

fn set_text(text: &str, table: &Table, key: &str, value: &str) -> Result<String, EditError> {
    let mut out = String::with_capacity(text.len() + key.len() + value.len() + 8);
    if let Some(field) = table.get(key) {
        match &field.item.value {
            Value::Table(_) | Value::Tables(_) => return Err(EditError::KeyIsTable),
            _ => {
                out.push_str(&text[..field.item.start]);
                push_string(&mut out, value);
                out.push_str(&text[field.item.end..]);
                return Ok(out);
            }
        }
    }
    let before = &text[..table.body_end];
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    out.push_str(before);
    if !before.is_empty() && !before.ends_with('\n') {
        out.push_str(newline);
    }
    push_key(&mut out, key);
    out.push_str(" = ");
    push_string(&mut out, value);
    out.push_str(newline);
    out.push_str(&text[table.body_end..]);
    Ok(out)
}
