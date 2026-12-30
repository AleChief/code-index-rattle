//! Связи уровня конфигурации: состав подсистем и планов обмена, цели
//! определяемых типов, функциональные опции (`xml/metadata_refs.rs`).

use crate::nfc::nfc;
use crate::paths;
use crate::scan::Scan;
use crate::store::Links;
use crate::tags;
use crate::types;
use ci_bsl_base::{BslData, DataLink};
use ci_bsl_meta::dump_info;
use ci_xml::{Event, Reader};
use std::collections::HashMap;

pub fn parse_subsystem_content(content: &str) -> Result<Vec<String>, String> {
    tags::item_texts(content, Some("Content"), "Item")
}

pub fn parse_exchange_plan_content(content: &str) -> Result<Vec<String>, String> {
    tags::item_texts(content, None, "Metadata")
}

pub fn parse_functional_option_content(content: &str) -> Result<Vec<String>, String> {
    tags::item_texts(content, Some("Content"), "Object")
}

/// Объект, где хранится значение опции (первые два сегмента), и исходный текст.
pub fn split_location(text: &str) -> Option<(String, String)> {
    let mut parts = text.splitn(3, '.');
    let kind = parts.next()?;
    let name = parts.next()?;
    if kind.is_empty() || name.is_empty() {
        return None;
    }
    Some((format!("{kind}.{name}"), text.to_string()))
}

/// Последний непустой `<Location>` функциональной опции.
pub fn parse_functional_option_location(content: &str) -> Result<Option<(String, String)>, String> {
    let texts = tags::item_texts(content, None, "Location")?;
    Ok(match texts.last() {
        Some(text) => split_location(text.as_str()),
        None => None,
    })
}

/// Типы определяемого типа. Контейнер `<Type>` отличается от значений
/// `<v8:Type>` только префиксом, поэтому сравнивается имя целиком.
pub fn parse_defined_type_targets(content: &str) -> Result<Vec<(String, bool)>, String> {
    let mut reader = Reader::new(content);
    let mut found: Vec<String> = Vec::new();
    let mut inside = false;
    let mut expected = false;
    let mut text = String::new();
    loop {
        let event = match reader.next() {
            Ok(event) => event,
            Err(error) => {
                return Err(format!(
                    "ошибка парсинга на позиции {}: {}",
                    reader.offset(),
                    error.message
                ));
            }
        };
        match event {
            Event::Start { name, .. } => {
                if name.as_str() == "Type" {
                    inside = true;
                } else if inside && name.as_str().ends_with(":Type") {
                    expected = true;
                }
            }
            Event::Text(part) => {
                if expected {
                    text.push_str(part.as_str());
                }
            }
            Event::End { name } => {
                if expected {
                    let value = tags::trimmed(text.as_str());
                    text.clear();
                    if !value.is_empty() {
                        found.push(value);
                    }
                    expected = false;
                }
                if name.as_str() == "Type" {
                    inside = false;
                }
            }
            Event::Empty { .. } => {
                expected = false;
                text.clear();
            }
            Event::Eof => return Ok(types::targets_of(&found)),
            _ => {}
        }
    }
}

/// Идентификаторы объектов из `ConfigDumpInfo.xml` и их полные имена. Записи
/// модулей (`uuid.Module`) — не объекты. Оборванная опись — ошибка.
pub fn parse_dump_info_ids(content: &str) -> Result<Vec<(String, String)>, String> {
    let mut found: Vec<(String, String)> = Vec::new();
    for row in dump_info::parse(content)? {
        if let (Some(id), Some(full_name)) = (row.id, row.name) {
            if !id.contains('.') {
                found.push((id, full_name));
            }
        }
    }
    Ok(found)
}

/// Идентификаторы всех областей; при совпадении остаётся последняя область. Об испорченной
/// описи запись в `metadata_parse_issues` уже оставил `ci_bsl_meta`.
fn id_map(scan: &Scan) -> HashMap<String, String> {
    let mut map: HashMap<String, String> = HashMap::new();
    for area in &scan.areas {
        let path = paths::join(area.as_str(), "ConfigDumpInfo.xml");
        if !scan.is_file(path.as_str()) {
            continue;
        }
        if let Ok(content) = scan.read_text(path.as_str()) {
            if let Ok(ids) = parse_dump_info_ids(content.as_str()) {
                for (id, full_name) in ids {
                    map.insert(id, full_name);
                }
            }
        }
    }
    map
}

pub fn link(from: &str, path: &str, to: &str, kind: &str) -> DataLink {
    DataLink {
        from_object: from.to_string(),
        from_path: path.to_string(),
        to_object: to.to_string(),
        link_kind: kind.to_string(),
        is_composite: false,
        is_universal: false,
        to_object_key: ci_bsl_base::key(to),
    }
}

/// Добавляет цели определяемого типа.
pub fn push_defined_type(
    from: &str,
    targets: Vec<(String, bool)>,
    links: &mut Links,
    data: &mut BslData,
) {
    let composite = targets.len() > 1;
    for (to, universal) in targets {
        let mut row = link(from, "", to.as_str(), "defined_type_content");
        row.is_composite = composite;
        row.is_universal = universal;
        links.push(row, data);
    }
}

struct Ids {
    map: Option<HashMap<String, String>>,
}

impl Ids {
    /// Имя объекта состава. В выгрузке расширения заимствованный объект указан
    /// идентификатором; без описи он пропускается.
    fn resolve(&mut self, item: String, scan: &Scan) -> Option<String> {
        if item.contains('.') {
            return Some(item);
        }
        if self.map.is_none() {
            self.map = Some(id_map(scan));
        }
        match &self.map {
            Some(map) => map.get(item.as_str()).cloned(),
            None => None,
        }
    }
}

fn collect_subsystems(
    area: &str,
    scan: &Scan,
    ids: &mut Ids,
    links: &mut Links,
    data: &mut BslData,
) {
    let dir = paths::join(area, "Subsystems");
    for path in &scan.subsystems {
        if !paths::is_under(path.as_str(), dir.as_str()) {
            continue;
        }
        let from = match paths::subsystem_full_name(dir.as_str(), path.as_str()) {
            Some(name) => name,
            None => continue,
        };
        let content = match scan.read_text(path.as_str()) {
            Ok(content) => content,
            Err(_) => continue,
        };
        for item in parse_subsystem_content(content.as_str()).unwrap_or_default() {
            if let Some(to) = ids.resolve(item, scan) {
                links.push(
                    link(from.as_str(), "", to.as_str(), "subsystem_content"),
                    data,
                );
            }
        }
    }
}

fn collect_exchange_plans(area: &str, scan: &Scan, links: &mut Links, data: &mut BslData) {
    let dir = paths::join(area, "ExchangePlans");
    for path in &scan.exchange_content {
        if !paths::is_under(path.as_str(), dir.as_str()) {
            continue;
        }
        // `<План>/Ext/Content.xml`
        let plan = match paths::parent(path.as_str()) {
            Some(ext) => paths::parent_name(ext),
            None => continue,
        };
        let content = match scan.read_text(path.as_str()) {
            Ok(content) => content,
            Err(_) => continue,
        };
        let from = format!("ExchangePlan.{}", nfc(plan));
        for to in parse_exchange_plan_content(content.as_str()).unwrap_or_default() {
            links.push(
                link(from.as_str(), "", to.as_str(), "exchange_plan_content"),
                data,
            );
        }
    }
}

fn collect_defined_types(area: &str, scan: &Scan, links: &mut Links, data: &mut BslData) {
    let dir = paths::join(area, "DefinedTypes");
    for path in &scan.defined_types {
        if paths::parent(path.as_str()) != Some(dir.as_str()) {
            continue;
        }
        let content = match scan.read_text(path.as_str()) {
            Ok(content) => content,
            Err(_) => continue,
        };
        let from = format!("DefinedType.{}", nfc(paths::stem(path.as_str())));
        let targets = parse_defined_type_targets(content.as_str()).unwrap_or_default();
        push_defined_type(from.as_str(), targets, links, data);
    }
}

fn collect_functional_options(area: &str, scan: &Scan, links: &mut Links, data: &mut BslData) {
    let dir = paths::join(area, "FunctionalOptions");
    for path in &scan.functional_options {
        if paths::parent(path.as_str()) != Some(dir.as_str()) {
            continue;
        }
        let content = match scan.read_text(path.as_str()) {
            Ok(content) => content,
            Err(_) => continue,
        };
        let from = format!("FunctionalOption.{}", nfc(paths::stem(path.as_str())));
        if let Ok(Some((to, raw))) = parse_functional_option_location(content.as_str()) {
            let row = link(
                from.as_str(),
                raw.as_str(),
                to.as_str(),
                "functional_option_location",
            );
            links.push(row, data);
        }
        for to in parse_functional_option_content(content.as_str()).unwrap_or_default() {
            links.push(
                link(from.as_str(), "", to.as_str(), "functional_option_content"),
                data,
            );
        }
    }
}

/// Связи выгрузки Конфигуратора, области по порядку.
pub fn collect(scan: &Scan, links: &mut Links, data: &mut BslData) {
    let mut ids = Ids { map: None };
    for area in &scan.areas {
        collect_subsystems(area.as_str(), scan, &mut ids, links, data);
        collect_exchange_plans(area.as_str(), scan, links, data);
        collect_defined_types(area.as_str(), scan, links, data);
        collect_functional_options(area.as_str(), scan, links, data);
    }
}
