//! Рёбра связей данных из XML объекта Конфигуратора.

use crate::common::metadata_reference;
use crate::header::local;
use crate::links::{Edge, MAIN_SCHEMA, direct, push_field_edges, push_value_type_edges};
use ci_xml::{Event, Reader};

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

/// Реквизит, измерение или ресурс, который сейчас читается.
struct Field {
    name: Option<String>,
    link_kind: &'static str,
    types: Vec<String>,
}

#[derive(Default)]
struct Parse {
    out: Vec<Edge>,
    field: Option<Field>,
    table: Option<String>,
    want_table_name: bool,
    in_field_type: bool,
    in_registers: bool,
    in_owners: bool,
    /// Объект — план видов характеристик: у него связан и тип значения.
    is_characteristics: bool,
    in_value_type: bool,
    value_types: Vec<String>,
    depth: usize,
}

impl Parse {
    /// Открывает тег; возвращает, чей текст он начинает.
    fn open(&mut self, name: &str) -> Option<Target> {
        self.depth += 1;
        let tag = local(name);
        if self.depth == 2 {
            self.is_characteristics = tag == "ChartOfCharacteristicTypes";
        }
        match tag {
            "TabularSection" => self.want_table_name = true,
            "Attribute" | "Dimension" | "Resource" | "AddressingAttribute" => {
                let link_kind = match tag {
                    "Dimension" => "register_dim",
                    "AddressingAttribute" => "addressing_attr",
                    _ if self.table.is_some() => "tabular_attr",
                    _ => "attr",
                };
                self.field = Some(Field {
                    name: None,
                    link_kind,
                    types: Vec::new(),
                });
            }
            "Name" => match &self.field {
                Some(field) => {
                    if field.name.is_none() {
                        return Some(Target::FieldName);
                    }
                }
                None => {
                    if self.want_table_name {
                        return Some(Target::TableName);
                    }
                }
            },
            "RegisterRecords" => self.in_registers = true,
            "Item" if self.in_registers => return Some(Target::Register),
            "Owners" => self.in_owners = true,
            "Item" if self.in_owners => return Some(Target::Owner),
            MAIN_SCHEMA if self.field.is_none() => return Some(Target::MainSchema),
            _ => return self.open_type(name),
        }
        None
    }

    fn open_type(&mut self, name: &str) -> Option<Target> {
        if name == "Type" {
            if self.field.is_some() {
                self.in_field_type = true;
            } else if self.is_characteristics && self.depth == 4 {
                self.in_value_type = true;
            }
        } else if name.ends_with(":Type") || name.ends_with(":TypeSet") {
            if self.field.is_some() && self.in_field_type {
                return Some(Target::FieldType);
            }
            if self.in_value_type {
                return Some(Target::ValueType);
            }
        }
        None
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
                    field.types.push(text.to_string());
                }
            }
            Target::TableName => {
                self.table = Some(text.to_string());
                self.want_table_name = false;
            }
            Target::ValueType => self.value_types.push(text.to_string()),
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

    fn close(&mut self, name: &str) {
        match local(name) {
            "Attribute" | "Dimension" | "Resource" | "AddressingAttribute" => {
                if let Some(field) = self.field.take() {
                    self.finish_field(&field);
                }
                self.in_field_type = false;
            }
            "TabularSection" => self.table = None,
            "RegisterRecords" => self.in_registers = false,
            "Owners" => self.in_owners = false,
            _ => {
                if name == "Type" {
                    self.in_field_type = false;
                    if self.in_value_type && self.field.is_none() {
                        self.in_value_type = false;
                        push_value_type_edges(&self.value_types, &mut self.out);
                    }
                }
            }
        }
        self.depth = self.depth.saturating_sub(1);
    }

    fn finish_field(&mut self, field: &Field) {
        if let Some(name) = &field.name {
            let from_path = match &self.table {
                Some(table) => format!("{table}.{name}"),
                None => name.clone(),
            };
            push_field_edges(
                from_path.as_str(),
                field.link_kind,
                &field.types,
                &mut self.out,
            );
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
                if let Some(next) = state.open(name.as_str()) {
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
                state.close(name.as_str());
            }
            Ok(Event::Empty { .. }) => {
                target = Target::Nothing;
                text.clear();
            }
            Ok(Event::Eof) => return Ok(state.out),
            Ok(_) => {}
            Err(error) => {
                return Err(format!(
                    "object XML: ошибка парсинга на позиции {}: {}",
                    reader.offset(),
                    error.message
                ));
            }
        }
    }
}
