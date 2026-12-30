//! Рёбра связей данных из `.mdo` 1C:EDT.

use crate::common::metadata_reference;
use crate::links::{Edge, MAIN_SCHEMA, classify_type, direct, push_value_type_edges};
use crate::mdo_xml::type_to_cfg;
use ci_xml::{Event, Reader, local_name};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Target {
    Nothing,
    FieldName,
    TableName,
    FieldType,
    ValueType,
    Register,
    Owner,
    MainSchema,
}

struct Field {
    name: Option<String>,
    link_kind: &'static str,
    types: Vec<String>,
}

#[derive(Default)]
struct Parse {
    out: Vec<Edge>,
    field: Option<Field>,
    in_table: bool,
    table: Option<String>,
    want_table_name: bool,
    in_standard: bool,
    in_field_type: bool,
    is_characteristics: bool,
    in_value_type: bool,
    value_types: Vec<String>,
    depth: usize,
}

fn link_kind(tag: &str, in_table: bool) -> Option<&'static str> {
    match tag {
        "attributes" => Some(if in_table { "tabular_attr" } else { "attr" }),
        "dimensions" => Some("register_dim"),
        "resources" => Some("attr"),
        "addressingAttributes" => Some("addressing_attr"),
        _ => None,
    }
}

impl Parse {
    /// Открывает тег; возвращает, чей текст он начинает.
    fn open(&mut self, tag: &str) -> Option<Target> {
        self.depth += 1;
        if self.depth == 1 {
            self.is_characteristics = tag == "ChartOfCharacteristicTypes";
        }
        if tag == "standardAttributes" {
            self.in_standard = true;
        }
        if self.in_standard {
            return None;
        }
        if let Some(link_kind) = link_kind(tag, self.in_table) {
            self.field = Some(Field {
                name: None,
                link_kind,
                types: Vec::new(),
            });
            return None;
        }
        if tag == "tabularSections" {
            self.in_table = true;
            self.want_table_name = true;
            self.table = None;
            return None;
        }
        if let Some(field) = &self.field {
            match tag {
                "name" if field.name.is_none() => return Some(Target::FieldName),
                "types" if self.in_field_type => return Some(Target::FieldType),
                "type" => self.in_field_type = true,
                _ => {}
            }
            return None;
        }
        match tag {
            "name" if self.want_table_name => Some(Target::TableName),
            "owners" => Some(Target::Owner),
            "types" if self.in_value_type => Some(Target::ValueType),
            "registerRecords" => Some(Target::Register),
            "mainDataCompositionSchema" => Some(Target::MainSchema),
            "type" => {
                if self.is_characteristics && self.depth == 2 {
                    self.in_value_type = true;
                }
                None
            }
            _ => None,
        }
    }

    fn take(&mut self, target: Target, text: &str) {
        if text.is_empty() {
            return;
        }
        match target {
            Target::Nothing => {}
            Target::FieldName => {
                if let Some(field) = &mut self.field {
                    field.name = Some(text.to_string());
                }
            }
            Target::FieldType => {
                if let Some(field) = &mut self.field {
                    field.types.push(type_to_cfg(text));
                }
            }
            Target::TableName => {
                self.table = Some(text.to_string());
                self.want_table_name = false;
            }
            Target::ValueType => self.value_types.push(type_to_cfg(text)),
            Target::Register => self.out.push(direct("", text, "recorder")),
            Target::Owner => self.out.push(direct("", text, "owner")),
            Target::MainSchema => {
                if let Some(object) = metadata_reference(text) {
                    self.out
                        .push(direct(MAIN_SCHEMA, object, "metadata_property"));
                }
            }
        }
    }

    fn close(&mut self, tag: &str) {
        self.depth = self.depth.saturating_sub(1);
        if tag == "standardAttributes" {
            self.in_standard = false;
            return;
        }
        if self.in_standard {
            return;
        }
        if link_kind(tag, false).is_some() {
            if let Some(field) = self.field.take() {
                self.finish_field(&field);
            }
            self.in_field_type = false;
            return;
        }
        match tag {
            "tabularSections" => {
                self.in_table = false;
                self.table = None;
                self.want_table_name = false;
            }
            "type" => {
                self.in_field_type = false;
                if self.in_value_type && self.field.is_none() {
                    self.in_value_type = false;
                    push_value_type_edges(&self.value_types, &mut self.out);
                }
            }
            _ => {}
        }
    }

    /// В отличие от формата Конфигуратора, цели идут в порядке файла, повторы
    /// не убираются и большой перечень в `*Multiple` не сворачивается.
    fn finish_field(&mut self, field: &Field) {
        let name = match &field.name {
            Some(name) => name,
            None => return,
        };
        let from_path = match &self.table {
            Some(table) if field.link_kind == "tabular_attr" => format!("{table}.{name}"),
            _ => name.clone(),
        };
        let mut targets: Vec<(String, bool)> = Vec::new();
        for item in &field.types {
            if let Some(target) = classify_type(item.as_str()) {
                targets.push(target);
            }
        }
        let is_composite = targets.len() > 1;
        for (to_object, is_universal) in targets {
            self.out.push(Edge {
                from_path: from_path.clone(),
                to_object,
                link_kind: field.link_kind,
                is_composite,
                is_universal,
            });
        }
    }
}

/// Рёбра объекта. Испорченный файл рёбер не даёт вовсе, как в оригинале.
pub fn parse(xml: &str) -> Result<Vec<Edge>, String> {
    let mut reader = Reader::new(xml);
    let mut state = Parse::default();
    let mut target = Target::Nothing;
    let mut text = String::new();
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => {
                if let Some(next) = state.open(local_name(name.as_str())) {
                    target = next;
                }
            }
            Ok(Event::Text(part)) => {
                if target != Target::Nothing {
                    text.push_str(part.as_str());
                }
            }
            Ok(Event::End { name }) => {
                state.take(target, text.trim());
                target = Target::Nothing;
                text.clear();
                state.close(local_name(name.as_str()));
            }
            Ok(Event::Empty { .. }) => {
                target = Target::Nothing;
                text.clear();
            }
            Ok(Event::Eof) => return Ok(state.out),
            Ok(_) => {}
            Err(error) => return Err(format!("mdo data_links: {}", error.message)),
        }
    }
}
