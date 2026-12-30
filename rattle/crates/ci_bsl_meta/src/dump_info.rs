//! `ConfigDumpInfo.xml`: опись выгрузки с идентификаторами и версиями объектов.

use crate::files::Repo;
use crate::paths;
use ci_xml::{Attribute, Event, Reader, local_name};

/// Строка описи. Поля пусты, если атрибута нет или его значение не раскрылось.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    /// `Catalog.Контрагенты.Attribute.ИНН`.
    pub name: Option<String>,
    /// UUID; у модулей — с хвостом: `uuid.Module`.
    pub id: Option<String>,
    /// Есть у объектов и модулей, у реквизитов нет.
    pub version: Option<String>,
}

fn row_of(attributes: Vec<Attribute>) -> Row {
    let mut row = Row::default();
    for attribute in attributes {
        match attribute.name.as_str() {
            "name" => row.name = Some(attribute.value),
            "id" => row.id = Some(attribute.value),
            "configVersion" => row.version = Some(attribute.value),
            _ => {}
        }
    }
    row
}

/// Все строки описи. Оборванный файл — ошибка, а не короткий список, где бы обрыв ни пришёлся:
/// посреди тега, между тегами или до корневого элемента. Оригинал обрыв между тегами принимает.
pub fn parse(xml: &str) -> Result<Vec<Row>, String> {
    let mut reader = Reader::new(xml);
    let mut rows: Vec<Row> = Vec::new();
    let mut has_root = xml.trim().is_empty();
    loop {
        match reader.next() {
            Ok(Event::Start { name, attributes }) | Ok(Event::Empty { name, attributes }) => {
                has_root = true;
                if local_name(name.as_str()) == "Metadata" {
                    rows.push(row_of(attributes));
                }
            }
            Ok(Event::Eof) if reader.depth() > 0 => {
                return Err(format!(
                    "ConfigDumpInfo.xml: файл оборван, не закрыто элементов: {}",
                    reader.depth()
                ));
            }
            Ok(Event::Eof) if !has_root => {
                return Err("ConfigDumpInfo.xml: файл оборван, корневого элемента нет".to_string());
            }
            Ok(Event::Eof) => return Ok(rows),
            Ok(_) => {}
            Err(error) => {
                return Err(format!(
                    "ConfigDumpInfo.xml: ошибка разбора на позиции {}: {}",
                    reader.offset(),
                    error.message
                ));
            }
        }
    }
}

/// Опись области. Её может не быть: это не ошибка. Пустой файл — ошибка: выгрузка пустой описи
/// не пишет, а оборванная запись оставляет.
pub fn read_area(repo: &Repo, area: &str) -> Result<Vec<Row>, String> {
    let path = paths::join(area, "ConfigDumpInfo.xml");
    if !repo.is_file(path.as_str()) {
        return Ok(Vec::new());
    }
    let text = repo.read(path.as_str())?;
    if text.trim().is_empty() {
        return Err("ConfigDumpInfo.xml: файл пуст".to_string());
    }
    parse(text.as_str())
}
