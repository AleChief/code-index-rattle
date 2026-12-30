//! Общее для ответов инструментов.

use ci_json::Json;
use ci_tools::page::PageInfo;

use crate::place::Revision;

pub type Fields = Vec<(String, Json)>;

pub fn put(fields: &mut Fields, name: &str, value: Json) {
    fields.push((name.to_string(), value));
}

pub fn number(value: usize) -> Json {
    Json::Int(value as i64)
}

/// Текст ответа: ключи по возрастанию на всех уровнях.
pub fn finish(fields: Fields) -> String {
    let mut answer = Json::Object(fields);
    answer.sort_keys();
    answer.to_text()
}

/// Начало знака с номером `number`; дальше конца — конец текста.
fn char_start(text: &str, number: usize) -> usize {
    match text.char_indices().nth(number) {
        Some((at, _)) => at,
        None => text.len(),
    }
}

/// Страница текста в знаках: `max` знаков со смещения `offset`.
pub fn text_page(text: &str, offset: usize, max: usize) -> (String, PageInfo) {
    let rest = &text[char_start(text, offset)..];
    let page = &rest[..char_start(rest, max)];
    let info = PageInfo::of_total(offset, page.chars().count(), text.chars().count());
    (page.to_string(), info)
}

/// Аргументы, закреплённые за коммитами: `HEAD` за время листания мог уйти вперёд, а
/// следующая страница обязана смотреть те же снимки.
pub fn pin(names: &[(&str, &Revision)]) -> Json {
    let mut out: Fields = Vec::new();
    for (name, rev) in names {
        put(&mut out, name, Json::String(rev.hash.to_hex()));
    }
    Json::Object(out)
}

pub fn pinned_range(from: &Revision, to: &Revision) -> Json {
    pin(&[("from", from), ("to", to)])
}

/// Блок страницы ответа, где показывать нечего: смещение подтверждается и здесь, иначе
/// соседний узел принял бы этот за прежнюю версию.
pub fn put_empty_page(fields: &mut Fields, offset: usize) {
    PageInfo::of_total(offset, 0, 0).put(fields);
}
