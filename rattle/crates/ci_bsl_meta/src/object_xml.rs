//! Состав объекта из XML Конфигуратора (`Catalogs/X.xml`).

use crate::header::local;
use crate::structure::{FieldDraft, FieldKind, ObjectStructure, StructTabular, pretty_type};
use ci_xml::{Event, Reader};

/// Чей текст сейчас ждём.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Target {
    Nothing,
    FieldName,
    TableName,
    FieldType,
    Language,
    Label,
    FillChecking,
    Indexing,
    Posting,
    Header,
    Owner,
    ValueType,
}

struct Parse {
    out: ObjectStructure,
    target: Target,
    field: Option<FieldDraft>,
    /// Имя свойства шапки, чьё значение сейчас читается.
    property: String,
    /// Открытая табличная часть.
    table: Option<usize>,
    want_table_name: bool,
    in_field_type: bool,
    in_value_type: bool,
    in_owners: bool,
    in_standard: bool,
    /// Внутри `<Synonym>` поля или самой табличной части.
    in_field_synonym: bool,
    language: Option<String>,
    depth: usize,
}

fn field_kind(tag: &str) -> Option<FieldKind> {
    match tag {
        "Attribute" => Some(FieldKind::Attribute),
        "AddressingAttribute" => Some(FieldKind::Addressing),
        "Dimension" => Some(FieldKind::Dimension),
        "Resource" => Some(FieldKind::Resource),
        "EnumValue" => Some(FieldKind::EnumValue),
        "Command" => Some(FieldKind::Command),
        _ => None,
    }
}

impl Parse {
    fn new() -> Parse {
        Parse {
            out: ObjectStructure::default(),
            target: Target::Nothing,
            field: None,
            property: String::new(),
            table: None,
            want_table_name: false,
            in_field_type: false,
            in_value_type: false,
            in_owners: false,
            in_standard: false,
            in_field_synonym: false,
            language: None,
            depth: 0,
        }
    }

    fn open(&mut self, name: &str) {
        self.depth += 1;
        let tag = local(name);
        if let Some(kind) = field_kind(tag) {
            self.field = Some(FieldDraft::new(kind));
            return;
        }
        if self.field.is_some() {
            self.open_in_field(name, tag);
        } else {
            self.open_in_object(name, tag);
        }
    }

    fn open_in_field(&mut self, name: &str, tag: &str) {
        match tag {
            "TabularSection" => self.want_table_name = true,
            "Name" => {
                let named = match &self.field {
                    Some(field) => field.name.is_some(),
                    None => true,
                };
                if !named {
                    self.target = Target::FieldName;
                }
            }
            "Owners" => self.in_owners = true,
            "Item" if self.in_owners => self.target = Target::Owner,
            "StandardAttributes" => self.in_standard = true,
            "Synonym" => {
                self.in_field_synonym = true;
                self.language = None;
            }
            "FillChecking" => self.target = Target::FillChecking,
            "Indexing" => self.target = Target::Indexing,
            _ => {
                if is_named_property(tag) {
                    return;
                }
                if name == "Type" {
                    self.in_field_type = true;
                } else if name.ends_with(":Type") || name.ends_with(":TypeSet") {
                    if self.in_field_type {
                        self.target = Target::FieldType;
                    } else if self.in_value_type {
                        self.target = Target::ValueType;
                    }
                } else {
                    self.open_label(name);
                }
            }
        }
    }

    fn open_label(&mut self, name: &str) {
        if self.in_field_synonym && name.ends_with(":lang") {
            self.target = Target::Language;
        } else if self.in_field_synonym && name.ends_with(":content") {
            self.target = Target::Label;
        }
    }

    fn open_in_object(&mut self, name: &str, tag: &str) {
        // Четвёртый уровень — свойства самого объекта:
        // MetaDataObject > Catalog > Properties > Type.
        let own = self.depth == 4;
        match tag {
            "TabularSection" => self.want_table_name = true,
            "Name" => {
                if self.want_table_name {
                    self.target = Target::TableName;
                }
            }
            "Posting"
            | "RealTimePosting"
            | "RegisterRecordsDeletion"
            | "RegisterRecordsWritingOnPost" => {
                self.property = tag.to_string();
                self.target = Target::Posting;
            }
            "Owners" => self.in_owners = true,
            "Item" if self.in_owners => self.target = Target::Owner,
            "StandardAttributes" => self.in_standard = true,
            // У стандартных реквизитов табличной части подписи свои.
            "Synonym" if self.table.is_some() && !self.in_standard => {
                self.in_field_synonym = true;
                self.language = None;
            }
            _ if is_named_property(tag) => {
                if !self.in_standard && (own || is_header_anywhere(tag)) {
                    self.property = tag.to_string();
                    self.target = Target::Header;
                }
            }
            _ => {
                if name == "Type" {
                    if !self.in_standard && own {
                        self.in_value_type = true;
                    }
                } else if name == "ExtDimensionTypes" && own {
                    // Виды субконто плана счетов — его тип значения.
                    self.target = Target::ValueType;
                } else if name.ends_with(":Type") || name.ends_with(":TypeSet") {
                    if self.in_value_type {
                        self.target = Target::ValueType;
                    }
                } else {
                    self.open_label(name);
                }
            }
        }
    }

    fn close(&mut self, name: &str, text: &str) {
        if self.target != Target::Nothing {
            self.take(text);
            self.target = Target::Nothing;
        }
        self.depth = self.depth.saturating_sub(1);
        let tag = local(name);
        if field_kind(tag).is_some() {
            if let Some(draft) = self.field.take() {
                self.finish_field(draft);
            }
            self.in_field_type = false;
            return;
        }
        match tag {
            "TabularSection" => self.table = None,
            "Owners" => self.in_owners = false,
            "Synonym" => self.in_field_synonym = false,
            "StandardAttributes" => self.in_standard = false,
            _ => {
                if name == "Type" {
                    self.in_field_type = false;
                    self.in_value_type = false;
                }
            }
        }
    }

    fn take(&mut self, text: &str) {
        match self.target {
            Target::TableName => {
                if !text.is_empty() {
                    self.out.tabular_sections.push(StructTabular {
                        name: text.to_string(),
                        synonym: None,
                        attributes: Vec::new(),
                    });
                    self.table = Some(self.out.tabular_sections.len() - 1);
                    self.want_table_name = false;
                }
            }
            Target::Posting => {
                if !text.is_empty() {
                    let property = std::mem::take(&mut self.property);
                    self.out.posting.push((property, text.to_string()));
                }
            }
            Target::Header => {
                if !text.is_empty() {
                    let property = std::mem::take(&mut self.property);
                    self.out.properties.push((property, text.to_string()));
                }
            }
            Target::Owner => {
                if !text.is_empty() {
                    self.out.owners.push(text.to_string());
                }
            }
            Target::ValueType => {
                if !text.is_empty() {
                    self.out.value_types.push(pretty_type(text));
                }
            }
            Target::Language => self.language = Some(text.to_string()),
            Target::Label => self.take_label(text),
            Target::Nothing => {}
            _ => self.take_field_text(text),
        }
    }

    /// Подпись поля или табличной части: русская главнее, иначе первая непустая.
    fn take_label(&mut self, text: &str) {
        let is_russian = self.language.as_deref() == Some("ru");
        let label = match (&mut self.field, self.table) {
            (Some(field), _) => &mut field.synonym,
            (None, Some(at)) => match self.out.tabular_sections.get_mut(at) {
                Some(table) => &mut table.synonym,
                None => return,
            },
            (None, None) => return,
        };
        if !text.is_empty() && (is_russian || label.is_none()) {
            *label = Some(text.to_string());
        }
    }

    fn take_field_text(&mut self, text: &str) {
        let field = match &mut self.field {
            Some(field) => field,
            None => return,
        };
        match self.target {
            Target::FillChecking => field.required = text == "ShowError",
            _ if text.is_empty() => {}
            Target::FieldName => field.name = Some(text.to_string()),
            Target::FieldType => field.types.push(text.to_string()),
            Target::Indexing => {
                if text != "DontIndex" {
                    field.indexing = Some(text.to_string());
                }
            }
            _ => {}
        }
    }

    fn finish_field(&mut self, mut draft: FieldDraft) {
        if draft.kind == FieldKind::Attribute && self.table.is_some() {
            draft.kind = FieldKind::TableAttribute;
        }
        self.out.push_field(draft, self.table);
    }
}

/// Свойство шапки, которое не спутать с тегами дочерних объектов.
fn is_header_anywhere(tag: &str) -> bool {
    match tag {
        "InformationRegisterPeriodicity"
        | "WriteMode"
        | "RegisterType"
        | "NumberType"
        | "NumberLength"
        | "NumberPeriodicity"
        | "CheckUnique"
        | "Autonumbering"
        | "Hierarchical"
        | "CodeLength"
        | "DescriptionLength"
        | "Numerator" => true,
        _ => false,
    }
}

/// Все свойства из белого списка: остальные берут только у самого объекта.
fn is_named_property(tag: &str) -> bool {
    match tag {
        "Addressing"
        | "MainAddressingAttribute"
        | "CurrentPerformer"
        | "MethodName"
        | "Use"
        | "Predefined"
        | "RestartCountOnFailure"
        | "RestartIntervalOnFailure" => true,
        _ => is_header_anywhere(tag),
    }
}

/// Состав объекта. Испорченный файл даёт прочитанное и причину в `incomplete`.
pub fn parse(xml: &str) -> ObjectStructure {
    let mut reader = Reader::new(xml);
    let mut state = Parse::new();
    let mut text = String::new();
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => state.open(name.as_str()),
            Ok(Event::Text(part)) => {
                if state.target != Target::Nothing {
                    text.push_str(part.as_str());
                }
            }
            Ok(Event::End { name }) => {
                state.close(name.as_str(), text.trim());
                text.clear();
            }
            Ok(Event::Empty { .. }) => {
                state.target = Target::Nothing;
                text.clear();
            }
            Ok(Event::Eof) => {
                if state.depth != 0 {
                    state.out.incomplete = Some(format!(
                        "файл объекта оборван: не закрыто элементов — {}, поля после обрыва не прочитаны",
                        state.depth
                    ));
                }
                return state.out;
            }
            Ok(_) => {}
            // Прочитанное до ошибки остаётся: структура возвращается с признаком.
            Err(error) => {
                state.out.incomplete = Some(format!(
                    "ошибка разметки на позиции {}: {}; поля после ошибки не прочитаны",
                    reader.offset(),
                    error.message
                ));
                return state.out;
            }
        }
    }
}
