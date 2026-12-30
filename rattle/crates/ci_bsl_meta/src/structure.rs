//! Состав объекта: реквизиты, табличные части, измерения, свойства шапки.
//! Печатается в `metadata_objects.attributes_json`.

use ci_json::Json;
use std::collections::{BTreeMap, BTreeSet};

/// Реквизит, измерение или ресурс.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StructField {
    pub name: String,
    /// Тип в нотации 1С: `СправочникСсылка.Номенклатура`, составной через ` | `,
    /// без типа — `—`.
    pub type_str: String,
    pub synonym: Option<String>,
    /// `FillChecking` = `ShowError`.
    pub required: bool,
    /// `Indexing`, кроме `DontIndex`.
    pub indexing: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StructTabular {
    pub name: String,
    /// Русская подпись, а без неё — первая непустая.
    pub synonym: Option<String>,
    pub attributes: Vec<StructField>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObjectStructure {
    pub attributes: Vec<StructField>,
    pub dimensions: Vec<StructField>,
    pub resources: Vec<StructField>,
    /// Реквизиты адресации задачи.
    pub addressing_attributes: Vec<StructField>,
    pub tabular_sections: Vec<StructTabular>,
    pub enum_values: Vec<String>,
    pub predefined: Vec<String>,
    /// Свойства проведения документа: имя и значение.
    pub posting: Vec<(String, String)>,
    pub owners: Vec<String>,
    /// Тип значения константы, характеристик и подобных.
    pub value_types: Vec<String>,
    /// Прочие свойства шапки: имя и значение.
    pub properties: Vec<(String, String)>,
    /// Подписи значений перечисления, если отличаются от имён.
    pub enum_synonyms: Vec<(String, String)>,
    pub commands: Vec<(String, Option<String>)>,
    /// Почему файл разобран не до конца. Относится к файлу, а не к объекту:
    /// в JSON не входит и при слиянии копий не переносится.
    pub incomplete: Option<String>,
}

/// Куда попадёт поле, когда его описание закончится.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FieldKind {
    Attribute,
    /// Реквизит табличной части.
    TableAttribute,
    Dimension,
    Resource,
    Addressing,
    EnumValue,
    Command,
}

/// Описание поля, которое сейчас читается.
#[derive(Debug, Clone)]
pub struct FieldDraft {
    pub kind: FieldKind,
    pub name: Option<String>,
    pub types: Vec<String>,
    pub synonym: Option<String>,
    pub required: bool,
    pub indexing: Option<String>,
}

impl FieldDraft {
    pub fn new(kind: FieldKind) -> FieldDraft {
        FieldDraft {
            kind,
            name: None,
            types: Vec::new(),
            synonym: None,
            required: false,
            indexing: None,
        }
    }
}

fn strings_json(items: &[String]) -> Json {
    let mut values: Vec<Json> = Vec::new();
    for item in items {
        values.push(Json::text(item.as_str()));
    }
    Json::Array(values)
}

/// Объект JSON из пар: при повторе имени остаётся последнее значение.
fn pairs_json(pairs: &[(String, String)]) -> Json {
    let mut values: BTreeMap<&str, &str> = BTreeMap::new();
    for (name, value) in pairs {
        values.insert(name.as_str(), value.as_str());
    }
    let mut fields: Vec<(String, Json)> = Vec::new();
    for (name, value) in values {
        fields.push((name.to_string(), Json::text(value)));
    }
    Json::Object(fields)
}

fn field_json(field: &StructField) -> Json {
    let mut fields = vec![
        ("name".to_string(), Json::text(field.name.as_str())),
        ("type".to_string(), Json::text(field.type_str.as_str())),
    ];
    if let Some(synonym) = &field.synonym {
        if !synonym.is_empty() && *synonym != field.name {
            fields.push(("synonym".to_string(), Json::text(synonym.as_str())));
        }
    }
    if field.required {
        fields.push(("required".to_string(), Json::Bool(true)));
    }
    if let Some(indexing) = &field.indexing {
        fields.push(("indexing".to_string(), Json::text(indexing.as_str())));
    }
    Json::Object(fields)
}

fn fields_json(items: &[StructField]) -> Json {
    let mut values: Vec<Json> = Vec::new();
    for item in items {
        values.push(field_json(item));
    }
    Json::Array(values)
}

fn tables_json(tables: &[StructTabular]) -> Json {
    let mut values: Vec<Json> = Vec::new();
    for table in tables {
        let mut fields = vec![
            ("name".to_string(), Json::text(table.name.as_str())),
            ("attributes".to_string(), fields_json(&table.attributes)),
        ];
        if let Some(synonym) = &table.synonym {
            fields.push(("synonym".to_string(), Json::text(synonym.as_str())));
        }
        values.push(Json::Object(fields));
    }
    Json::Array(values)
}

fn commands_json(commands: &[(String, Option<String>)]) -> Json {
    let mut values: Vec<Json> = Vec::new();
    for (name, synonym) in commands {
        let mut fields = vec![("name".to_string(), Json::text(name.as_str()))];
        if let Some(synonym) = synonym {
            fields.push(("synonym".to_string(), Json::text(synonym.as_str())));
        }
        values.push(Json::Object(fields));
    }
    Json::Array(values)
}

/// Дописывает поля, которых ещё нет: у одноимённых остаётся первая версия.
fn merge_fields(into: &mut Vec<StructField>, add: &[StructField]) {
    let mut known: BTreeSet<String> = BTreeSet::new();
    for field in into.iter() {
        known.insert(field.name.clone());
    }
    for field in add {
        if known.insert(field.name.clone()) {
            into.push(field.clone());
        }
    }
}

fn merge_names(into: &mut Vec<String>, add: &[String]) {
    let mut known: BTreeSet<String> = BTreeSet::new();
    for name in into.iter() {
        known.insert(name.clone());
    }
    for name in add {
        if known.insert(name.clone()) {
            into.push(name.clone());
        }
    }
}

fn merge_pairs<T: Clone>(into: &mut Vec<(String, T)>, add: &[(String, T)]) {
    let mut known: BTreeSet<String> = BTreeSet::new();
    for pair in into.iter() {
        known.insert(pair.0.clone());
    }
    for pair in add {
        if known.insert(pair.0.clone()) {
            into.push(pair.clone());
        }
    }
}

impl ObjectStructure {
    /// Пустую структуру в индекс не пишут.
    pub fn is_empty(&self) -> bool {
        self.attributes.is_empty()
            && self.dimensions.is_empty()
            && self.resources.is_empty()
            && self.addressing_attributes.is_empty()
            && self.tabular_sections.is_empty()
            && self.enum_values.is_empty()
            && self.predefined.is_empty()
            && self.posting.is_empty()
            && self.owners.is_empty()
            && self.value_types.is_empty()
            && self.properties.is_empty()
            && self.commands.is_empty()
    }

    /// `attributes`, `dimensions`, `resources` и `tabular_sections` есть всегда,
    /// остальные разделы — только непустые. Ключи по возрастанию.
    pub fn to_json(&self) -> Json {
        let mut fields = vec![
            ("attributes".to_string(), fields_json(&self.attributes)),
            ("dimensions".to_string(), fields_json(&self.dimensions)),
            ("resources".to_string(), fields_json(&self.resources)),
            (
                "tabular_sections".to_string(),
                tables_json(&self.tabular_sections),
            ),
        ];
        if !self.addressing_attributes.is_empty() {
            let items = fields_json(&self.addressing_attributes);
            fields.push(("addressing_attributes".to_string(), items));
        }
        for (key, names) in [
            ("enum_values", &self.enum_values),
            ("predefined", &self.predefined),
            ("owners", &self.owners),
            ("value_types", &self.value_types),
        ] {
            if !names.is_empty() {
                fields.push((key.to_string(), strings_json(names)));
            }
        }
        for (key, pairs) in [
            ("posting", &self.posting),
            ("properties", &self.properties),
            ("enum_synonyms", &self.enum_synonyms),
        ] {
            if !pairs.is_empty() {
                fields.push((key.to_string(), pairs_json(pairs)));
            }
        }
        if !self.commands.is_empty() {
            fields.push(("commands".to_string(), commands_json(&self.commands)));
        }
        let mut json = Json::Object(fields);
        json.sort_keys();
        json
    }

    /// Дополняет структуру копией объекта из следующей области. Своё важнее:
    /// у одноимённых полей остаётся тип отсюда, добавляется только новое.
    pub fn merge_from(&mut self, other: &ObjectStructure) {
        merge_fields(&mut self.attributes, &other.attributes);
        merge_fields(&mut self.dimensions, &other.dimensions);
        merge_fields(&mut self.resources, &other.resources);
        merge_fields(
            &mut self.addressing_attributes,
            &other.addressing_attributes,
        );
        let mut places: BTreeMap<String, usize> = BTreeMap::new();
        for at in 0..self.tabular_sections.len() {
            let name = self.tabular_sections[at].name.clone();
            places.entry(name).or_insert(at);
        }
        for table in &other.tabular_sections {
            match places.get(table.name.as_str()) {
                Some(&at) => {
                    let known = &mut self.tabular_sections[at];
                    merge_fields(&mut known.attributes, &table.attributes);
                    if known.synonym.is_none() {
                        known.synonym = table.synonym.clone();
                    }
                }
                None => {
                    places.insert(table.name.clone(), self.tabular_sections.len());
                    self.tabular_sections.push(table.clone());
                }
            }
        }
        merge_names(&mut self.enum_values, &other.enum_values);
        merge_names(&mut self.predefined, &other.predefined);
        merge_names(&mut self.owners, &other.owners);
        merge_names(&mut self.value_types, &other.value_types);
        merge_pairs(&mut self.posting, &other.posting);
        merge_pairs(&mut self.properties, &other.properties);
        merge_pairs(&mut self.enum_synonyms, &other.enum_synonyms);
        merge_pairs(&mut self.commands, &other.commands);
    }

    /// Раскладывает прочитанное поле по разделам. `table` — номер открытой
    /// табличной части. Поле без имени пропускается.
    pub fn push_field(&mut self, draft: FieldDraft, table: Option<usize>) {
        let name = match draft.name {
            Some(name) if !name.is_empty() => name,
            _ => return,
        };
        // Подпись, равная имени, ничего не добавляет.
        let label = match &draft.synonym {
            Some(synonym) if !synonym.is_empty() && *synonym != name => Some(synonym.clone()),
            _ => None,
        };
        match draft.kind {
            FieldKind::EnumValue => {
                if let Some(label) = label {
                    self.enum_synonyms.push((name.clone(), label));
                }
                self.enum_values.push(name);
                return;
            }
            FieldKind::Command => {
                self.commands.push((name, label));
                return;
            }
            _ => {}
        }
        let field = StructField {
            name,
            type_str: pretty_types(&draft.types),
            synonym: draft.synonym,
            required: draft.required,
            indexing: draft.indexing,
        };
        match draft.kind {
            FieldKind::Dimension => self.dimensions.push(field),
            FieldKind::Resource => self.resources.push(field),
            FieldKind::Addressing => self.addressing_attributes.push(field),
            FieldKind::TableAttribute => {
                let open = match table {
                    Some(at) => self.tabular_sections.get_mut(at),
                    None => None,
                };
                match open {
                    Some(section) => section.attributes.push(field),
                    None => self.attributes.push(field),
                }
            }
            _ => self.attributes.push(field),
        }
    }
}

/// Типы поля одной строкой: `Строка | СправочникСсылка.Контрагенты`.
pub fn pretty_types(types: &[String]) -> String {
    if types.is_empty() {
        return "—".to_string();
    }
    let mut out = String::new();
    let mut last: Option<String> = None;
    for name in types {
        let pretty = pretty_type(name.as_str());
        if last.as_deref() == Some(pretty.as_str()) {
            continue;
        }
        if last.is_some() {
            out.push_str(" | ");
        }
        out.push_str(pretty.as_str());
        last = Some(pretty);
    }
    out
}

/// Один тип из `<v8:Type>` в нотации 1С; незнакомый — без префикса схемы.
pub fn pretty_type(name: &str) -> String {
    let name = name.trim();
    match name {
        "xs:string" => return "Строка".to_string(),
        "xs:decimal" => return "Число".to_string(),
        "xs:boolean" => return "Булево".to_string(),
        "xs:dateTime" | "xs:date" => return "Дата".to_string(),
        _ => {}
    }
    if let Some(rest) = name.strip_prefix("cfg:") {
        if let Some(defined) = rest.strip_prefix("DefinedType.") {
            return format!("ОпределяемыйТип.{defined}");
        }
        if let Some(at) = rest.find('.') {
            if let Some(kind) = rest[..at].strip_suffix("Ref") {
                return format!("{}.{}", russian_ref(kind), &rest[at + 1..]);
            }
        } else if let Some(kind) = rest.strip_suffix("Ref") {
            return russian_ref(kind);
        }
        return rest.to_string();
    }
    match name.strip_prefix("v8:") {
        Some(rest) => rest.to_string(),
        None => name.to_string(),
    }
}

/// `Catalog` → `СправочникСсылка`; у незнакомого вида остаётся английское имя.
fn russian_ref(kind: &str) -> String {
    let name = match kind {
        "Catalog" => "СправочникСсылка",
        "Document" => "ДокументСсылка",
        "Enum" => "ПеречислениеСсылка",
        "ChartOfCharacteristicTypes" => "ПланВидовХарактеристикСсылка",
        "ChartOfAccounts" => "ПланСчетовСсылка",
        "ChartOfCalculationTypes" => "ПланВидовРасчетаСсылка",
        "ExchangePlan" => "ПланОбменаСсылка",
        "BusinessProcess" => "БизнесПроцессСсылка",
        "BusinessProcessRoutePoint" => "ТочкаМаршрутаБизнесПроцессаСсылка",
        "Task" => "ЗадачаСсылка",
        "Any" => "ЛюбаяСсылка",
        other => return format!("{other}Ссылка"),
    };
    name.to_string()
}
