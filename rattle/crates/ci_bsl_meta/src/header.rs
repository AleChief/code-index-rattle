//! Шапка объекта в XML Конфигуратора: вид, имя, синоним, принадлежность
//! расширению, вид макета, имена предопределённых элементов.

use ci_json::Json;
use ci_xml::{Event, Reader};
use std::collections::BTreeMap;

/// Подписи синонима: код языка → текст.
pub type Labels = BTreeMap<String, String>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Header {
    pub meta_type: String,
    pub name: String,
    /// Русская подпись, а без неё — первая непустая.
    pub synonym: Option<String>,
    pub labels: Labels,
}

/// Колонка `synonyms_json`: без подписей — `None`, а не `{}`.
pub fn labels_json(labels: &Labels) -> Option<String> {
    if labels.is_empty() {
        return None;
    }
    let mut fields: Vec<(String, Json)> = Vec::new();
    for (language, text) in labels {
        fields.push((language.clone(), Json::text(text.as_str())));
    }
    Some(Json::Object(fields).to_text())
}

/// Имя тега без префикса — после первого двоеточия, как в разборах объектов у оригинала.
pub fn local(name: &str) -> &str {
    match name.find(':') {
        Some(at) => &name[at + 1..],
        None => name,
    }
}

#[derive(Default)]
struct HeaderParse {
    meta_type: Option<String>,
    name: Option<String>,
    synonym: Option<String>,
    labels: Labels,
    in_synonym: bool,
    synonym_done: bool,
    language: Option<String>,
    want_name: bool,
    want_language: bool,
    want_content: bool,
}

impl HeaderParse {
    fn open(&mut self, tag: &str) {
        if tag == "Name" && self.name.is_none() && !self.in_synonym {
            self.want_name = true;
        } else if tag == "Synonym" && !self.synonym_done && !self.in_synonym {
            self.in_synonym = true;
        } else if self.in_synonym && tag == "lang" {
            self.want_language = true;
        } else if self.in_synonym && tag == "content" {
            self.want_content = true;
        }
    }

    fn wants_text(&self) -> bool {
        self.want_name || self.want_language || self.want_content
    }

    /// Текст закрытого тега достаётся первому из ожиданий.
    fn close(&mut self, tag: &str, text: &str) {
        if self.want_name {
            self.want_name = false;
            if !text.is_empty() {
                self.name = Some(text.to_string());
            }
        } else if self.want_language {
            self.want_language = false;
            self.language = if text.is_empty() {
                None
            } else {
                Some(text.to_string())
            };
        } else if self.want_content {
            self.want_content = false;
            self.take_content(text);
        }
        if tag == "Synonym" && self.in_synonym {
            self.in_synonym = false;
            self.synonym_done = true;
        }
    }

    fn take_content(&mut self, text: &str) {
        let language = self.language.take();
        if text.is_empty() {
            return;
        }
        let russian = match &language {
            Some(language) => language.as_str() == "ru",
            None => false,
        };
        if let Some(language) = language {
            self.labels.insert(language, text.to_string());
        }
        if russian || self.synonym.is_none() {
            self.synonym = Some(text.to_string());
        }
    }

    fn forget_wants(&mut self) {
        self.want_name = false;
        self.want_language = false;
        self.want_content = false;
    }

    fn is_complete(&self) -> bool {
        self.meta_type.is_some() && self.name.is_some() && self.synonym_done
    }
}

/// Шапка объекта. Дальше `<ChildObjects>` не читает; `None`, если нет вида или имени.
pub fn parse(xml: &str) -> Option<Header> {
    let mut reader = Reader::new(xml);
    let mut state = HeaderParse::default();
    let mut depth = 0usize;
    let mut text = String::new();
    while !state.is_complete() {
        match reader.next() {
            Ok(Event::Start { name, .. }) => {
                depth += 1;
                let tag = local(name.as_str());
                if state.meta_type.is_none() && depth == 2 && tag != "MetaDataObject" {
                    state.meta_type = Some(tag.to_string());
                }
                if tag == "ChildObjects" {
                    break;
                }
                state.open(tag);
            }
            Ok(Event::Text(part)) => {
                if state.wants_text() {
                    text.push_str(part.as_str());
                }
            }
            Ok(Event::End { name }) => {
                depth = depth.saturating_sub(1);
                state.close(local(name.as_str()), text.trim());
                text.clear();
            }
            Ok(Event::Empty { .. }) => {
                state.forget_wants();
                text.clear();
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    Some(Header {
        meta_type: state.meta_type?,
        name: state.name?,
        synonym: state.synonym,
        labels: state.labels,
    })
}

/// `<ObjectBelonging>` из шапки: `Adopted` — заимствован, `Native` — свой.
/// Конфигуратор пишет тег только у заимствованных.
pub fn object_belonging(xml: &str) -> Option<String> {
    let mut reader = Reader::new(xml);
    let mut wanted = false;
    let mut text = String::new();
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => {
                let tag = local(name.as_str());
                if tag == "ChildObjects" {
                    return None;
                }
                wanted = tag == "ObjectBelonging";
            }
            Ok(Event::Text(part)) => {
                if wanted {
                    text.push_str(part.as_str());
                }
            }
            Ok(Event::End { .. }) => {
                if wanted {
                    wanted = false;
                    let value = text.trim();
                    if !value.is_empty() {
                        return Some(value.to_string());
                    }
                    text.clear();
                }
            }
            Ok(Event::Empty { .. }) => {
                wanted = false;
                text.clear();
            }
            Ok(Event::Eof) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

/// Вид макета из `<TemplateType>`. Без тега платформа считает макет табличным
/// документом, но оригинал в этом случае вида не пишет.
pub fn template_type(xml: &str) -> Option<String> {
    let mut reader = Reader::new(xml);
    let mut wanted = false;
    let mut text = String::new();
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => {
                if local(name.as_str()) == "TemplateType" {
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
                    let value = text.trim();
                    if !value.is_empty() {
                        return Some(value.to_string());
                    }
                    text.clear();
                }
            }
            Ok(Event::Empty { .. }) => {
                wanted = false;
                text.clear();
            }
            Ok(Event::Eof) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

/// Имена предопределённых элементов из `Ext/Predefined.xml`: первое `<Name>`
/// каждого `<Item>`. Испорченный файл даёт прочитанное до ошибки.
pub fn predefined_names(xml: &str) -> Vec<String> {
    let mut reader = Reader::new(xml);
    let mut names: Vec<String> = Vec::new();
    let mut in_item = false;
    let mut want_name = false;
    let mut taking = false;
    let mut text = String::new();
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => match local(name.as_str()) {
                "Item" => {
                    in_item = true;
                    want_name = true;
                }
                "Name" => {
                    if in_item && want_name {
                        taking = true;
                    }
                }
                _ => {}
            },
            Ok(Event::Text(part)) => {
                if taking {
                    text.push_str(part.as_str());
                }
            }
            Ok(Event::End { name }) => {
                if taking {
                    taking = false;
                    let value = text.trim();
                    if !value.is_empty() {
                        names.push(value.to_string());
                        want_name = false;
                    }
                    text.clear();
                }
                if local(name.as_str()) == "Item" {
                    in_item = false;
                }
            }
            Ok(Event::Empty { .. }) => {
                taking = false;
                text.clear();
            }
            Ok(Event::Eof) | Err(_) => return names,
            Ok(_) => {}
        }
    }
}
