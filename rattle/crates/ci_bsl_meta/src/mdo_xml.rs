//! Состав объекта из `.mdo` 1C:EDT.

use crate::structure::{FieldDraft, FieldKind, ObjectStructure, StructTabular, pretty_type};
use ci_xml::{Event, Reader, local_name};

/// Тип из `.mdo` в записи Конфигуратора: `CatalogRef.X` → `cfg:CatalogRef.X`,
/// `String` → `xs:string`. Прочие типы платформы — как есть.
pub fn type_to_cfg(name: &str) -> String {
    let name = name.trim();
    match name {
        "String" => return "xs:string".to_string(),
        "Number" => return "xs:decimal".to_string(),
        "Boolean" => return "xs:boolean".to_string(),
        "Date" | "DateTime" | "Time" => return "xs:dateTime".to_string(),
        _ => {}
    }
    if name == "AnyRef"
        || name.ends_with("Ref")
        || name.contains("Ref.")
        || name.starts_with("DefinedType.")
    {
        return format!("cfg:{name}");
    }
    name.to_string()
}

/// `realTimePosting` → `RealTimePosting`: ключи те же, что у Конфигуратора.
fn capitalize(tag: &str) -> String {
    let mut out = String::new();
    for symbol in tag.chars() {
        if out.is_empty() {
            out.push(symbol.to_ascii_uppercase());
        } else {
            out.push(symbol);
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Target {
    Nothing,
    FieldName,
    TableName,
    FieldType,
    Language,
    Synonym,
    FillChecking,
    Indexing,
    Posting,
    Header,
    Owner,
    Predefined,
    ValueType,
}

struct Parse {
    out: ObjectStructure,
    target: Target,
    field: Option<FieldDraft>,
    property: String,
    /// Открытая табличная часть.
    table: Option<usize>,
    want_table_name: bool,
    in_standard: bool,
    in_field_type: bool,
    /// Внутри `<synonym>` поля или самой табличной части: язык — отдельным элементом.
    in_synonym: bool,
    language: String,
    in_predefined: bool,
    /// Внутри предопределённого элемента, имя которого ещё не взято.
    in_item: bool,
    item_named: bool,
    in_value_type: bool,
    /// Корневой тег — 1, его прямые дети — 2.
    depth: usize,
}

fn field_kind(tag: &str) -> Option<FieldKind> {
    match tag {
        "attributes" => Some(FieldKind::Attribute),
        "dimensions" => Some(FieldKind::Dimension),
        "resources" => Some(FieldKind::Resource),
        "addressingAttributes" => Some(FieldKind::Addressing),
        "enumValues" => Some(FieldKind::EnumValue),
        "commands" => Some(FieldKind::Command),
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
            in_standard: false,
            in_field_type: false,
            in_synonym: false,
            language: String::new(),
            in_predefined: false,
            in_item: false,
            item_named: false,
            in_value_type: false,
            depth: 0,
        }
    }

    fn open(&mut self, tag: &str) {
        self.depth += 1;
        if tag == "standardAttributes" {
            self.in_standard = true;
        }
        if self.in_standard {
            return;
        }
        if let Some(mut kind) = field_kind(tag) {
            if kind == FieldKind::Attribute && self.table.is_some() {
                kind = FieldKind::TableAttribute;
            }
            self.field = Some(FieldDraft::new(kind));
            return;
        }
        match tag {
            "tabularSections" => {
                self.want_table_name = true;
                self.out.tabular_sections.push(StructTabular::default());
                self.table = Some(self.out.tabular_sections.len() - 1);
            }
            "predefined" if self.depth == 2 => self.in_predefined = true,
            // Элементы внутри предопределённых сюда не относятся.
            "items" if self.in_predefined && self.depth == 3 => {
                self.in_item = true;
                self.item_named = false;
            }
            _ => {
                if self.field.is_some() {
                    self.open_in_field(tag);
                } else {
                    self.open_in_object(tag);
                }
            }
        }
    }

    fn open_in_field(&mut self, tag: &str) {
        match tag {
            "name" => {
                let named = match &self.field {
                    Some(field) => field.name.is_some(),
                    None => true,
                };
                if !named {
                    self.target = Target::FieldName;
                }
            }
            "synonym" => self.open_synonym(),
            "type" => self.in_field_type = true,
            "types" if self.in_field_type => self.target = Target::FieldType,
            "key" if self.in_synonym => self.target = Target::Language,
            "value" if self.in_synonym => self.target = Target::Synonym,
            "fillChecking" => self.target = Target::FillChecking,
            "indexing" => self.target = Target::Indexing,
            _ => {}
        }
    }

    fn open_synonym(&mut self) {
        self.in_synonym = true;
        self.language.clear();
    }

    fn open_in_object(&mut self, tag: &str) {
        // Такие же теги бывают внутри предопределённых элементов.
        let own = self.depth == 2;
        match tag {
            "name" => {
                if self.want_table_name {
                    self.target = Target::TableName;
                } else if self.in_item && !self.item_named {
                    self.target = Target::Predefined;
                }
            }
            "synonym" if self.table.is_some() && self.depth == 3 => self.open_synonym(),
            "key" if self.in_synonym => self.target = Target::Language,
            "value" if self.in_synonym => self.target = Target::Synonym,
            "owners" if own => self.target = Target::Owner,
            "extDimensionTypes" if own => self.target = Target::ValueType,
            "type" if own => self.in_value_type = true,
            "types" if self.in_value_type => self.target = Target::ValueType,
            "posting"
            | "realTimePosting"
            | "registerRecordsDeletion"
            | "registerRecordsWritingOnPost" => {
                self.property = capitalize(tag);
                self.target = Target::Posting;
            }
            "informationRegisterPeriodicity"
            | "writeMode"
            | "registerType"
            | "numberType"
            | "numberLength"
            | "numberPeriodicity"
            | "checkUnique"
            | "autonumbering"
            | "hierarchical"
            | "codeLength"
            | "descriptionLength" => {
                self.property = capitalize(tag);
                self.target = Target::Header;
            }
            "addressing"
            | "mainAddressingAttribute"
            | "currentPerformer"
            | "methodName"
            | "use"
            | "restartCountOnFailure"
            | "restartIntervalOnFailure"
                if own =>
            {
                self.property = capitalize(tag);
                self.target = Target::Header;
            }
            _ => {}
        }
    }

    /// Подпись поля или табличной части: русская главнее, иначе первая непустая.
    fn take_label(&mut self, text: &str) {
        let label = match (&mut self.field, self.table) {
            (Some(field), _) => &mut field.synonym,
            (None, Some(at)) => match self.out.tabular_sections.get_mut(at) {
                Some(table) => &mut table.synonym,
                None => return,
            },
            (None, None) => return,
        };
        if !text.is_empty() && (self.language == "ru" || label.is_none()) {
            *label = Some(text.to_string());
        }
    }

    fn take(&mut self, text: &str) {
        match self.target {
            Target::Language => {
                self.language = text.to_string();
                return;
            }
            Target::Synonym => {
                self.take_label(text);
                return;
            }
            _ => {}
        }
        if let Some(field) = &mut self.field {
            match self.target {
                Target::FillChecking => field.required = text == "ShowError",
                _ if text.is_empty() => {}
                Target::FieldName => field.name = Some(text.to_string()),
                Target::FieldType => field.types.push(type_to_cfg(text)),
                Target::Indexing => {
                    if text != "DontIndex" {
                        field.indexing = Some(text.to_string());
                    }
                }
                _ => {}
            }
        }
        if text.is_empty() {
            return;
        }
        match self.target {
            Target::TableName => {
                if let Some(at) = self.table {
                    if let Some(table) = self.out.tabular_sections.get_mut(at) {
                        table.name = text.to_string();
                    }
                }
                self.want_table_name = false;
            }
            Target::Posting => {
                let property = std::mem::take(&mut self.property);
                self.out.posting.push((property, text.to_string()));
            }
            Target::Header => {
                let property = std::mem::take(&mut self.property);
                self.out.properties.push((property, text.to_string()));
            }
            Target::Owner => self.out.owners.push(text.to_string()),
            Target::Predefined => {
                self.out.predefined.push(text.to_string());
                self.item_named = true;
            }
            Target::ValueType => {
                let pretty = pretty_type(type_to_cfg(text).as_str());
                self.out.value_types.push(pretty);
            }
            _ => {}
        }
    }

    fn close(&mut self, tag: &str, text: &str) {
        if self.target != Target::Nothing {
            self.take(text);
            self.target = Target::Nothing;
        }
        self.depth = self.depth.saturating_sub(1);
        if tag == "standardAttributes" {
            self.in_standard = false;
            return;
        }
        if self.in_standard {
            return;
        }
        if field_kind(tag).is_some() {
            if let Some(draft) = self.field.take() {
                self.out.push_field(draft, self.table);
            }
            self.in_field_type = false;
            self.in_synonym = false;
            return;
        }
        match tag {
            "tabularSections" => {
                self.table = None;
                self.want_table_name = false;
            }
            "synonym" => self.in_synonym = false,
            "type" => {
                self.in_field_type = false;
                self.in_value_type = false;
            }
            "predefined" => self.in_predefined = false,
            "items" => self.in_item = false,
            _ => {}
        }
    }
}

/// Состав объекта. Испорченный файл — ошибка: в EDT прочитанное не сохраняют.
pub fn parse(xml: &str) -> Result<ObjectStructure, String> {
    let mut reader = Reader::new(xml);
    let mut state = Parse::new();
    let mut text = String::new();
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => state.open(local_name(name.as_str())),
            Ok(Event::Text(part)) => {
                if state.target != Target::Nothing {
                    text.push_str(part.as_str());
                }
            }
            Ok(Event::End { name }) => {
                state.close(local_name(name.as_str()), text.trim());
                text.clear();
            }
            Ok(Event::Empty { .. }) => {
                state.target = Target::Nothing;
                text.clear();
            }
            Ok(Event::Eof) => return Ok(state.out),
            Ok(_) => {}
            Err(error) => return Err(format!("mdo structure: {}", error.message)),
        }
    }
}
