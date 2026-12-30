//! Идентификаторы объектов, форм и команд из XML Конфигуратора и `.mdo` EDT.

use ci_xml::{Attribute, Event, Reader, local_name};
use std::collections::BTreeMap;

/// Значение атрибута `uuid`. Пустое тоже значение: решает вызывающий.
fn uuid_of(attributes: &[Attribute]) -> Option<String> {
    for attribute in attributes {
        if attribute.name == "uuid" {
            return Some(attribute.value.clone());
        }
    }
    None
}

/// UUID объекта: атрибут первого тега внутри `<MetaDataObject>`.
pub fn object_uuid(xml: &str) -> Option<String> {
    let mut reader = Reader::new(xml);
    let mut opened = 0usize;
    loop {
        match reader.next() {
            Ok(Event::Start { attributes, .. }) | Ok(Event::Empty { attributes, .. }) => {
                opened += 1;
                if opened == 2 {
                    return uuid_of(&attributes);
                }
            }
            Ok(Event::Eof) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

/// UUID формы: у описания `Forms/<Имя>.xml` он внутри `<MetaDataObject>`, у
/// самой `Form.xml` — в корневом теге.
pub fn form_uuid(xml: &str) -> Option<String> {
    if let Some(uuid) = object_uuid(xml) {
        return Some(uuid);
    }
    let mut reader = Reader::new(xml);
    loop {
        match reader.next() {
            Ok(Event::Start { attributes, .. }) | Ok(Event::Empty { attributes, .. }) => {
                return uuid_of(&attributes);
            }
            Ok(Event::Eof) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

/// Имя команды объекта → UUID. Имя — первый непустой текст внутри `<Command>`:
/// у параметров команды есть свои `<Name>`.
pub fn command_uuids(xml: &str) -> BTreeMap<String, String> {
    let mut reader = Reader::new(xml);
    let mut found: BTreeMap<String, String> = BTreeMap::new();
    let mut uuid: Option<String> = None;
    let mut wanted = false;
    let mut text = String::new();
    loop {
        match reader.next() {
            Ok(Event::Start { name, attributes }) => {
                if local_name(name.as_str()) == "Command" {
                    uuid = uuid_of(&attributes);
                    wanted = uuid.is_some();
                }
            }
            Ok(Event::Text(part)) => {
                if wanted {
                    text.push_str(part.as_str());
                }
            }
            Ok(Event::End { .. }) => {
                if wanted {
                    wanted = false;
                    let name = text.trim().to_string();
                    text.clear();
                    if !name.is_empty() {
                        if let Some(uuid) = uuid.take() {
                            found.insert(name, uuid);
                        }
                    }
                }
            }
            Ok(Event::Empty { .. }) => {
                wanted = false;
                text.clear();
            }
            Ok(Event::Eof) | Err(_) => return found,
            Ok(_) => {}
        }
    }
}

/// Идентификаторы из `.mdo`: у форм и команд EDT своих файлов описания нет.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MdoUuids {
    pub root: Option<String>,
    pub forms: BTreeMap<String, String>,
    pub commands: BTreeMap<String, String>,
}

/// UUID самого объекта, его форм и команд за один проход. При повторе имени
/// остаётся первое описание с непустым UUID.
pub fn mdo_uuids(xml: &str) -> MdoUuids {
    let mut reader = Reader::new(xml);
    let mut found = MdoUuids::default();
    let mut root_seen = false;
    let mut depth = 0usize;
    // UUID открытого описания и признак, что это форма.
    let mut current: Option<String> = None;
    let mut is_form = false;
    let mut wanted = false;
    let mut text = String::new();
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => {
                depth += 1;
                if !root_seen {
                    root_seen = true;
                    found.root = mdo_uuid(&reader);
                }
                let tag = local_name(name.as_str());
                if depth == 2 && (tag == "forms" || tag == "commands") {
                    is_form = tag == "forms";
                    current = mdo_uuid(&reader);
                } else if depth == 3 && tag == "name" && current.is_some() {
                    wanted = true;
                }
            }
            Ok(Event::Text(part)) => {
                if wanted {
                    text.push_str(part.as_str());
                }
            }
            Ok(Event::End { .. }) => {
                if wanted {
                    wanted = false;
                    let name = text.trim().to_string();
                    text.clear();
                    let names = if is_form {
                        &mut found.forms
                    } else {
                        &mut found.commands
                    };
                    if let Some(uuid) = &current {
                        if !names.contains_key(name.as_str()) {
                            names.insert(name, uuid.clone());
                        }
                    }
                }
                if depth == 2 {
                    current = None;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Empty { .. }) => {
                if !root_seen {
                    root_seen = true;
                    found.root = mdo_uuid(&reader);
                }
                wanted = false;
                text.clear();
            }
            Ok(Event::Eof) | Err(_) => return found,
            Ok(_) => {}
        }
    }
}

/// Непустой UUID последнего открытого тега `.mdo`; префикс у имени атрибута
/// допустим. Сущности не раскрываются, как и в оригинале.
fn mdo_uuid(reader: &Reader) -> Option<String> {
    let attributes = reader.attributes_raw();
    let mut i = 0;
    while i < attributes.len() {
        if local_name(attributes[i].name.as_str()) == "uuid" {
            if attributes[i].value.is_empty() {
                return None;
            }
            return Some(attributes[i].value.clone());
        }
        i += 1;
    }
    None
}
