//! Шапка объекта и описания его макетов из `.mdo` 1C:EDT.

use crate::header::Header;
use ci_xml::{Event, Reader, local_name};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Target {
    Nothing,
    Name,
    Language,
    Label,
    TemplateType,
}

/// Начало состава объекта: шапка кончилась.
fn starts_content(tag: &str) -> bool {
    match tag {
        "attributes"
        | "tabularSections"
        | "dimensions"
        | "resources"
        | "addressingAttributes"
        | "enumValues"
        | "commands"
        | "forms" => true,
        _ => false,
    }
}

/// Шапка `.mdo`: вид — корневой тег, имя — его прямой `<name>`. Синоним — первая
/// непустая подпись на любом языке. `None`, если вида или имени нет.
pub fn parse(xml: &str) -> Option<Header> {
    let mut reader = Reader::new(xml);
    let mut header = Header::default();
    let mut has_root = false;
    let mut in_synonym = false;
    let mut language: Option<String> = None;
    let mut label: Option<String> = None;
    let mut target = Target::Nothing;
    let mut depth = 0usize;
    let mut text = String::new();
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => {
                depth += 1;
                let tag = local_name(name.as_str());
                if depth == 1 {
                    header.meta_type = tag.to_string();
                    has_root = true;
                } else if depth == 2 {
                    if starts_content(tag) {
                        break;
                    }
                    if tag == "name" && header.name.is_empty() {
                        target = Target::Name;
                    } else if tag == "synonym" {
                        in_synonym = true;
                        language = None;
                        label = None;
                    }
                } else if depth == 3 && in_synonym && target == Target::Nothing {
                    match tag {
                        "key" => target = Target::Language,
                        "value" => target = Target::Label,
                        _ => {}
                    }
                }
            }
            Ok(Event::Text(part)) => {
                if target != Target::Nothing {
                    text.push_str(part.as_str());
                }
            }
            Ok(Event::End { name }) => {
                let value = text.trim().to_string();
                text.clear();
                match target {
                    Target::Name => {
                        if !value.is_empty() {
                            header.name = value;
                        }
                    }
                    Target::Language => {
                        language = if value.is_empty() { None } else { Some(value) };
                    }
                    Target::Label => {
                        if !value.is_empty() {
                            if header.synonym.is_none() {
                                header.synonym = Some(value.clone());
                            }
                            label = Some(value);
                        }
                    }
                    _ => {}
                }
                target = Target::Nothing;
                if depth == 2 && in_synonym && local_name(name.as_str()) == "synonym" {
                    in_synonym = false;
                    if let (Some(language), Some(label)) = (language.take(), label.take()) {
                        header.labels.insert(language, label);
                    }
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Empty { .. }) => {
                target = Target::Nothing;
                text.clear();
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    if has_root && !header.name.is_empty() {
        Some(header)
    } else {
        None
    }
}

/// Макет объекта: описание лежит в `.mdo` владельца.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MdoTemplate {
    pub name: String,
    pub synonym: Option<String>,
    pub template_type: String,
}

/// Макеты из элементов `<templates>`. Без `<templateType>` макет — табличный
/// документ. Безымянные пропускаются.
pub fn templates(xml: &str) -> Vec<MdoTemplate> {
    let mut reader = Reader::new(xml);
    let mut found: Vec<MdoTemplate> = Vec::new();
    let mut in_template = false;
    let mut in_synonym = false;
    let mut language = String::new();
    let mut target = Target::Nothing;
    let mut depth = 0usize;
    let mut text = String::new();
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => {
                depth += 1;
                let tag = local_name(name.as_str());
                if depth == 2 && tag == "templates" {
                    in_template = true;
                    found.push(MdoTemplate {
                        name: String::new(),
                        synonym: None,
                        template_type: "SpreadsheetDocument".to_string(),
                    });
                } else if in_template && depth == 3 {
                    match tag {
                        "name" => target = Target::Name,
                        "synonym" => {
                            in_synonym = true;
                            language.clear();
                        }
                        "templateType" => target = Target::TemplateType,
                        _ => {}
                    }
                } else if in_template && depth == 4 && in_synonym {
                    match tag {
                        "key" => target = Target::Language,
                        "value" => target = Target::Label,
                        _ => {}
                    }
                }
            }
            Ok(Event::Text(part)) => {
                if target != Target::Nothing {
                    text.push_str(part.as_str());
                }
            }
            Ok(Event::End { name }) => {
                if target == Target::Language {
                    language = text.trim().to_string();
                } else if let Some(template) = found.last_mut() {
                    take_template_text(template, target, text.trim(), language.as_str());
                }
                target = Target::Nothing;
                text.clear();
                let tag = local_name(name.as_str());
                if depth == 2 && tag == "templates" {
                    in_template = false;
                }
                if tag == "synonym" {
                    in_synonym = false;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Empty { .. }) => {
                target = Target::Nothing;
                text.clear();
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    found.retain(|template: &MdoTemplate| !template.name.is_empty());
    found
}

/// Подпись русская, иначе первая непустая.
fn take_template_text(template: &mut MdoTemplate, target: Target, text: &str, language: &str) {
    if text.is_empty() {
        return;
    }
    match target {
        Target::Name => {
            if template.name.is_empty() {
                template.name = text.to_string();
            }
        }
        Target::Label => {
            if template.synonym.is_none() || language == "ru" {
                template.synonym = Some(text.to_string());
            }
        }
        Target::TemplateType => template.template_type = text.to_string(),
        _ => {}
    }
}
