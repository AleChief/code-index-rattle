//! Подписки на события и определяемые типы их источников
//! (`xml/event_subscriptions.rs`, `index_extras/subscriptions.rs`).

use crate::events::event_to_russian;
use crate::nfc::nfc;
use crate::paths;
use crate::scan::Scan;
use crate::tags;
use ci_bsl_base::{BslData, EventSubscription, SubscriptionDefinedType};
use ci_json::Json;
use ci_xml::{Event, Reader};
use std::collections::{HashMap, HashSet};

/// Источники подписки или состав определяемого типа: списки без повторов.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SourceTypes {
    pub sources: Vec<String>,
    pub type_sets: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Subscription {
    pub name: String,
    pub event: String,
    pub handler_module: String,
    pub handler_proc: String,
    pub sources: Vec<String>,
    pub type_sets: Vec<String>,
    pub warnings: Vec<String>,
    /// Заимствована расширением: событие и обработчик задаёт основная конфигурация.
    pub adopted: bool,
}

/// Описывает примитивное значение, а не тип источника.
fn is_qualifier(local: &str) -> bool {
    match local {
        "StringQualifiers"
        | "NumberQualifiers"
        | "DateQualifiers"
        | "BinaryDataQualifiers"
        | "Length"
        | "AllowedLength"
        | "Digits"
        | "FractionDigits"
        | "AllowedSign"
        | "DateFractions" => true,
        _ => false,
    }
}

fn sort_unique(list: &mut Vec<String>) {
    list.sort_by(|a: &String, b: &String| a.as_bytes().cmp(b.as_bytes()));
    list.dedup();
}

struct SourceParser {
    tags: Vec<String>,
    /// Глубина контейнера: столько тегов было открыто перед ним.
    active: Option<usize>,
    text: String,
    found: SourceTypes,
}

impl SourceParser {
    fn start(&mut self, name: &str, container: &str) {
        let local = tags::first_local(name);
        let in_properties = match self.tags.last() {
            Some(tag) => tag.as_str() == "Properties",
            None => false,
        };
        if local == container && in_properties {
            self.active = Some(self.tags.len());
        } else if self.active.is_some()
            && local != "Type"
            && local != "TypeSet"
            && !is_qualifier(local)
        {
            self.found
                .warnings
                .push(format!("unknown source element: {name}"));
        }
        self.tags.push(local.to_string());
        self.text.clear();
    }

    fn end(&mut self) {
        if let Some(depth) = self.active {
            let value = tags::trimmed(self.text.as_str());
            self.text.clear();
            if !value.is_empty() {
                match self.tags.last().map(|tag: &String| tag.as_str()) {
                    Some("Type") => self.found.sources.push(value),
                    Some("TypeSet") => self.found.type_sets.push(value),
                    _ => {}
                }
            }
            if self.tags.len() == depth + 1 {
                self.active = None;
            }
        }
        self.tags.pop();
    }
}

/// Типы внутри `<Properties><container>`: `Source` подписки или `Type`
/// определяемого типа. Ошибка разметки отбрасывает весь файл.
pub fn parse_source_types(content: &str, container: &str) -> Result<SourceTypes, String> {
    let mut reader = Reader::new(content);
    let mut parser = SourceParser {
        tags: Vec::new(),
        active: None,
        text: String::new(),
        found: SourceTypes::default(),
    };
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => parser.start(name.as_str(), container),
            Ok(Event::Empty { name, .. }) => {
                if parser.active.is_some() {
                    parser
                        .found
                        .warnings
                        .push(format!("empty source element: {name}"));
                }
            }
            Ok(Event::Text(part)) | Ok(Event::CData(part)) => {
                if parser.active.is_some() {
                    parser.text.push_str(part.as_str());
                }
            }
            Ok(Event::End { .. }) => parser.end(),
            Ok(Event::Eof) => {
                if reader.depth() > 0 {
                    let warning = format!("файл оборван, не закрыто элементов: {}", reader.depth());
                    parser.found.warnings.push(warning);
                }
                break;
            }
            Ok(_) => {}
            Err(error) => return Err(tags::root_cause(error.message.as_str()).to_string()),
        }
    }
    let mut found = parser.found;
    sort_unique(&mut found.sources);
    sort_unique(&mut found.type_sets);
    sort_unique(&mut found.warnings);
    Ok(found)
}

/// Модуль и процедура обработчика: режет по последней точке.
pub fn split_handler(handler: &str) -> (String, String) {
    match handler.rfind('.') {
        Some(at) => (handler[..at].to_string(), handler[at + 1..].to_string()),
        None => (String::new(), handler.to_string()),
    }
}

/// Событие и обработчик. У своей подписки обязательны оба, у заимствованной
/// могут отсутствовать.
pub fn event_and_handler(
    event: Option<String>,
    handler: Option<String>,
    adopted: bool,
) -> Option<(String, String)> {
    if adopted || (event.is_some() && handler.is_some()) {
        return Some((event.unwrap_or_default(), handler.unwrap_or_default()));
    }
    None
}

#[derive(Default)]
struct Header {
    tags: Vec<String>,
    inside: bool,
    text: String,
    name: Option<String>,
    event: Option<String>,
    handler: Option<String>,
}

impl Header {
    fn takes_text(&self) -> bool {
        if !self.inside {
            return false;
        }
        match self.tags.last().map(|tag: &String| tag.as_str()) {
            Some("Name") | Some("Event") | Some("Handler") => true,
            _ => false,
        }
    }

    fn in_properties(&self) -> bool {
        for tag in &self.tags {
            if tag.as_str() == "Properties" {
                return true;
            }
        }
        false
    }

    fn end(&mut self, local: &str) {
        let value = tags::trimmed(self.text.as_str());
        self.text.clear();
        if self.inside && !value.is_empty() {
            let in_properties = self.in_properties();
            match self.tags.last().map(|tag: &String| tag.as_str()) {
                Some("Name") => {
                    if in_properties && self.name.is_none() {
                        self.name = Some(value);
                    }
                }
                Some("Event") => {
                    if in_properties {
                        self.event = Some(value);
                    }
                }
                Some("Handler") => self.handler = Some(value),
                _ => {}
            }
        }
        if local == "EventSubscription" {
            self.inside = false;
        }
        self.tags.pop();
    }
}

/// Описание подписки Конфигуратора. `None` — это не подписка или у своей
/// подписки нет события либо обработчика.
pub fn parse_subscription_xml(content: &str) -> Result<Option<Subscription>, String> {
    let mut reader = Reader::new(content);
    let mut header = Header::default();
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => {
                let local = tags::first_local(name.as_str());
                if local == "EventSubscription" {
                    header.inside = true;
                }
                header.tags.push(local.to_string());
            }
            Ok(Event::End { name }) => header.end(tags::first_local(name.as_str())),
            Ok(Event::Text(part)) => {
                if header.takes_text() {
                    header.text.push_str(part.as_str());
                }
            }
            Ok(Event::Empty { .. }) => header.text.clear(),
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(error) => {
                return Err(format!(
                    "EventSubscription XML: ошибка парсинга на позиции {}: {}",
                    reader.offset(),
                    error.message
                ));
            }
        }
    }
    let name = match header.name {
        Some(name) => name,
        None => return Ok(None),
    };
    let adopted = tags::object_belonging(content).as_deref() == Some("Adopted");
    let (event, handler) = match event_and_handler(header.event, header.handler, adopted) {
        Some(found) => found,
        None => return Ok(None),
    };
    let (handler_module, handler_proc) = split_handler(handler.as_str());
    let types = parse_source_types(content, "Source")?;
    Ok(Some(Subscription {
        name,
        event: event_to_russian(event.as_str()).to_string(),
        handler_module,
        handler_proc,
        sources: types.sources,
        type_sets: types.type_sets,
        warnings: types.warnings,
        adopted,
    }))
}

fn list_json(texts: &[String]) -> Json {
    let mut items: Vec<Json> = Vec::new();
    for text in texts {
        items.push(Json::text(text.as_str()));
    }
    Json::Array(items)
}

/// Область, где лежит описание: папка на два уровня выше файла.
fn owner_of(root: &str, path: &str) -> String {
    let area = match paths::parent(path) {
        Some(dir) => paths::parent(dir),
        None => None,
    };
    match area {
        Some(area) => paths::relative(root, area),
        None => String::new(),
    }
}

fn collect_defined_types(scan: &Scan, data: &mut BslData) {
    for path in &scan.defined_types {
        let name = nfc(paths::stem(path.as_str()));
        let parsed = match scan.read_text(path.as_str()) {
            Ok(content) => parse_source_types(content.as_str(), "Type"),
            Err(reason) => Err(reason),
        };
        let types = match parsed {
            Ok(types) => types,
            // Испорченный файл не лишает индекс остальных подписок: тип остаётся
            // без состава, а причина видна в ответе инструмента.
            Err(reason) => SourceTypes {
                sources: Vec::new(),
                type_sets: Vec::new(),
                warnings: vec![format!(
                    "определяемый тип {} не прочитан ({}): {}",
                    name,
                    paths::relative(scan.root.as_str(), path.as_str()),
                    reason
                )],
            },
        };
        let json = Json::Object(vec![
            ("sources".to_string(), list_json(&types.sources)),
            ("type_sets".to_string(), list_json(&types.type_sets)),
            ("warnings".to_string(), list_json(&types.warnings)),
        ]);
        data.subscription_types.push(SubscriptionDefinedType {
            owner: owner_of(scan.root.as_str(), path.as_str()),
            name: name.to_string(),
            types_json: json.to_text(),
        });
    }
}

/// Подписки выгрузки Конфигуратора. Повтор имени в одной области обновляет строку.
pub fn collect(scan: &Scan, data: &mut BslData) {
    collect_defined_types(scan, data);
    let mut known: HashMap<(String, String), usize> = HashMap::new();
    for path in &scan.event_subscriptions {
        let content = match scan.read_text(path.as_str()) {
            Ok(content) => content,
            Err(_) => continue,
        };
        let found = match parse_subscription_xml(content.as_str()) {
            Ok(Some(found)) => found,
            _ => continue,
        };
        let row = EventSubscription {
            name: found.name.clone(),
            event: found.event,
            handler_module: found.handler_module,
            handler_proc: found.handler_proc,
            sources_json: Some(list_json(&found.sources).to_text()),
            owner: owner_of(scan.root.as_str(), path.as_str()),
            source_path: paths::relative(scan.root.as_str(), path.as_str()),
            type_sets_json: list_json(&found.type_sets).to_text(),
            warnings_json: list_json(&found.warnings).to_text(),
            adopted: found.adopted,
        };
        let id = (row.owner.clone(), found.name);
        let at = known.get(&id).copied();
        match at {
            Some(at) => data.subscriptions[at] = row,
            None => {
                known.insert(id, data.subscriptions.len());
                data.subscriptions.push(row);
            }
        }
    }
}

/// Записывает подписку EDT из файла `source_path`. Область и наборы типов остаются с
/// умолчаниями таблицы, повтор имени отбрасывается.
pub fn push_edt(
    found: Subscription,
    source_path: String,
    known: &mut HashSet<String>,
    data: &mut BslData,
) {
    if !known.insert(found.name.clone()) {
        return;
    }
    data.subscriptions.push(EventSubscription {
        name: found.name,
        event: found.event,
        handler_module: found.handler_module,
        handler_proc: found.handler_proc,
        sources_json: Some(list_json(&found.sources).to_text()),
        owner: String::new(),
        source_path,
        type_sets_json: "[]".to_string(),
        warnings_json: "[]".to_string(),
        adopted: found.adopted,
    });
}
