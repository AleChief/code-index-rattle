//! `Configuration.xml`: оглавление выгрузки Конфигуратора.

use crate::common::is_known_type;
use ci_xml::{Event, Reader};

#[derive(Debug, Clone, PartialEq)]
pub struct ObjectRef {
    pub meta_type: String,
    pub name: String,
}

/// Имя тега без префикса — после первого двоеточия, как у этого разбора в оригинале.
fn local(name: &str) -> &str {
    match name.find(':') {
        Some(at) => &name[at + 1..],
        None => name,
    }
}

/// Объекты из `<ChildObjects>` в порядке файла. Незнакомые виды пропускаются.
pub fn parse(xml: &str) -> Result<Vec<ObjectRef>, String> {
    let mut reader = Reader::new(xml);
    let mut objects: Vec<ObjectRef> = Vec::new();
    let mut in_children = false;
    // Открытый тег ближайшего уровня: у объекта внутри только текст.
    let mut open: Vec<bool> = Vec::new();
    let mut text = String::new();
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => {
                let tag = local(name.as_str());
                if tag == "ChildObjects" {
                    in_children = true;
                }
                open.push(is_known_type(tag));
            }
            Ok(Event::End { name }) => {
                let tag = local(name.as_str());
                let known = open.pop().unwrap_or(false);
                if in_children && known {
                    let object = text.trim();
                    if !object.is_empty() {
                        objects.push(ObjectRef {
                            meta_type: tag.to_string(),
                            name: object.to_string(),
                        });
                    }
                }
                text.clear();
                if tag == "ChildObjects" {
                    in_children = false;
                }
            }
            Ok(Event::Text(part)) => {
                if in_children && open.last().copied() == Some(true) {
                    text.push_str(part.as_str());
                }
            }
            Ok(Event::Empty { .. }) => text.clear(),
            Ok(Event::Eof) => return Ok(objects),
            Ok(_) => {}
            Err(error) => {
                return Err(format!(
                    "Configuration.xml: ошибка парсинга на позиции {}: {}",
                    reader.offset(),
                    error.message
                ));
            }
        }
    }
}
