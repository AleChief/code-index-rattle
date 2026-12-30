//! Подписи и типы полей прямо из XML Конфигуратора (`include_xml`) и подписи
//! табличных частей: в индексе их нет, читаются по запросу.

use crate::json::{array_of, get_mut, set, set_new, str_of, text};
use ci_json::Json;
use ci_xml::{Event, Reader, local_name};

/// Вид, имя и подпись объекта из шапки его описания.
pub struct Header {
    pub kind: String,
    pub name: String,
    pub synonym: Option<String>,
    /// Подписи по языкам.
    pub labels: Json,
}

#[derive(Clone, Copy, PartialEq)]
enum Want {
    Nothing,
    Name,
    Lang,
    Content,
}

struct HeaderScan {
    kind: Option<String>,
    name: Option<String>,
    synonym: Option<String>,
    labels: Json,
    in_synonym: bool,
    synonym_done: bool,
    lang: Option<String>,
    want: Want,
    text: String,
}

/// Шапка объекта; `depth` — сколько тегов уже открыто снаружи `content`.
pub fn parse_header(content: &str, depth: usize) -> Option<Header> {
    let mut reader = Reader::new(content);
    let mut depth = depth;
    let mut scan = HeaderScan {
        kind: None,
        name: None,
        synonym: None,
        labels: Json::Object(Vec::new()),
        in_synonym: false,
        synonym_done: false,
        lang: None,
        want: Want::Nothing,
        text: String::new(),
    };
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => {
                depth += 1;
                let local = local_name(name.as_str());
                if scan.kind.is_none() && depth == 2 && local != "MetaDataObject" {
                    scan.kind = Some(local.to_string());
                }
                if local == "ChildObjects" {
                    break;
                }
                header_start(&mut scan, local);
            }
            Ok(Event::Text(value)) => {
                if scan.want != Want::Nothing {
                    scan.text.push_str(value.as_str());
                }
            }
            Ok(Event::End { name }) => {
                header_text(&mut scan);
                depth = depth.saturating_sub(1);
                if local_name(name.as_str()) == "Synonym" && scan.in_synonym {
                    scan.in_synonym = false;
                    scan.synonym_done = true;
                }
            }
            Ok(Event::Empty { .. }) => {
                scan.want = Want::Nothing;
                scan.text.clear();
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
        if scan.kind.is_some() && scan.name.is_some() && scan.synonym_done {
            break;
        }
    }
    match (scan.kind, scan.name) {
        (Some(kind), Some(name)) => Some(Header {
            kind,
            name,
            synonym: scan.synonym,
            labels: scan.labels,
        }),
        _ => None,
    }
}

fn header_start(scan: &mut HeaderScan, local: &str) {
    if local == "Name" && scan.name.is_none() && !scan.in_synonym {
        scan.want = Want::Name;
    } else if local == "Synonym" && !scan.synonym_done && !scan.in_synonym {
        scan.in_synonym = true;
    } else if scan.in_synonym && local == "lang" {
        scan.want = Want::Lang;
    } else if scan.in_synonym && local == "content" {
        scan.want = Want::Content;
    }
}

fn header_text(scan: &mut HeaderScan) {
    let found = scan.text.trim().to_string();
    scan.text.clear();
    match scan.want {
        Want::Nothing => {}
        Want::Name => {
            if !found.is_empty() {
                scan.name = Some(found);
            }
        }
        Want::Lang => scan.lang = if found.is_empty() { None } else { Some(found) },
        Want::Content => {
            let lang = scan.lang.take();
            if !found.is_empty() {
                if let Some(lang) = &lang {
                    set(&mut scan.labels, lang.as_str(), text(found.as_str()));
                }
                let russian = match &lang {
                    Some(lang) => lang == "ru",
                    None => false,
                };
                if russian || scan.synonym.is_none() {
                    scan.synonym = Some(found);
                }
            }
        }
    }
    scan.want = Want::Nothing;
}

/// Массив секции структуры объекта.
fn section<'a>(target: &'a Json, key: &str) -> &'a [Json] {
    match target.get("attributes") {
        Some(attributes) => array_of(attributes, key),
        None => &[],
    }
}

fn check_header(content: &str, target: &Json) -> Result<Header, String> {
    let header = match parse_header(content, 0) {
        Some(header) => header,
        None => return Err("missing object header".to_string()),
    };
    let full_name = format!("{}.{}", header.kind, header.name);
    if str_of(target, "full_name") != Some(full_name.as_str()) {
        return Err("descriptor does not match object".to_string());
    }
    Ok(header)
}

/// Дописать подписи самих табличных частей. Читаются только их шапки.
pub fn add_table_labels(content: &str, target: &mut Json, include_xml: bool) -> Result<(), String> {
    check_header(content, target)?;
    let tables = match get_mut(target, "attributes") {
        Some(attributes) => match get_mut(attributes, "tabular_sections") {
            Some(Json::Array(tables)) => tables,
            _ => return Ok(()),
        },
        None => return Ok(()),
    };
    let mut reader = Reader::new(content);
    let mut depth = 0i64;
    loop {
        let start = reader.offset();
        match reader.next() {
            Ok(Event::Start { name, .. }) => {
                let local = local_name(name.as_str());
                let skipped = depth == 2 && local != "ChildObjects";
                if !skipped && depth != 3 {
                    depth += 1;
                    continue;
                }
                if let Err(error) = reader.read_to_end(name.as_str()) {
                    return Err(error.message);
                }
                if !skipped && local == "TabularSection" {
                    let end = reader.offset();
                    if let Some(xml) = reader.source().get(start..end) {
                        label_table(tables, xml, include_xml);
                    }
                }
            }
            Ok(Event::End { .. }) => depth -= 1,
            Ok(Event::Eof) => return Ok(()),
            Ok(_) => {}
            Err(error) => return Err(error.message),
        }
    }
}

fn label_table(tables: &mut [Json], xml: &str, include_xml: bool) {
    let header = match parse_header(xml, 1) {
        Some(header) => header,
        None => return,
    };
    for table in tables.iter_mut() {
        if str_of(table, "name") != Some(header.name.as_str()) {
            continue;
        }
        if let Some(label) = header.synonym {
            set_new(table, "synonym", Json::String(label));
        }
        if include_xml {
            set_new(table, "synonyms_xml", header.labels);
        }
        return;
    }
}

/// Поле описания: секция, табличная часть (пусто — сам объект), имя, подписи, типы.
struct XmlField {
    section: &'static str,
    table: String,
    name: String,
    labels: Json,
    types: Vec<String>,
}

#[derive(Default)]
struct XmlDetails {
    fields: Vec<XmlField>,
    enums: Vec<(String, Json)>,
    value_types: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Nothing,
    FieldName,
    TableName,
    FieldType,
    RootType,
    Lang,
    Content,
}

struct DetailScan {
    out: XmlDetails,
    /// Секция поля, внутри которого идёт разбор; пустая строка — значение перечисления.
    field: Option<&'static str>,
    name: Option<String>,
    types: Vec<String>,
    labels: Json,
    lang: Option<String>,
    table: Option<String>,
    expect_table: bool,
    in_type: bool,
    in_root_type: bool,
    in_standard: bool,
    in_synonym: bool,
    target: Target,
    text: String,
    depth: usize,
}

fn field_section(local: &str) -> Option<&'static str> {
    match local {
        "Attribute" => Some("attributes"),
        "AddressingAttribute" => Some("addressing_attributes"),
        "Dimension" => Some("dimensions"),
        "Resource" => Some("resources"),
        "Command" => Some("commands"),
        "EnumValue" => Some(""),
        _ => None,
    }
}

fn parse_details(content: &str) -> XmlDetails {
    let mut reader = Reader::new(content);
    let mut scan = DetailScan {
        out: XmlDetails::default(),
        field: None,
        name: None,
        types: Vec::new(),
        labels: Json::Object(Vec::new()),
        lang: None,
        table: None,
        expect_table: false,
        in_type: false,
        in_root_type: false,
        in_standard: false,
        in_synonym: false,
        target: Target::Nothing,
        text: String::new(),
        depth: 0,
    };
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => detail_start(&mut scan, name.as_str()),
            Ok(Event::Text(value)) => {
                if scan.target != Target::Nothing {
                    scan.text.push_str(value.as_str());
                }
            }
            Ok(Event::End { name }) => {
                detail_text(&mut scan);
                detail_end(&mut scan, name.as_str());
            }
            Ok(Event::Empty { .. }) => {
                scan.target = Target::Nothing;
                scan.text.clear();
            }
            Ok(Event::Eof) | Err(_) => return scan.out,
            Ok(_) => {}
        }
    }
}

fn detail_start(scan: &mut DetailScan, raw: &str) {
    let local = local_name(raw);
    scan.depth += 1;
    if let Some(found) = field_section(local) {
        scan.field = Some(found);
        scan.name = None;
        scan.types = Vec::new();
        scan.labels = Json::Object(Vec::new());
        return;
    }
    let in_field = scan.field.is_some();
    match local {
        "TabularSection" => scan.expect_table = true,
        "Name" => {
            if in_field {
                if scan.name.is_none() {
                    scan.target = Target::FieldName;
                }
            } else if scan.expect_table {
                scan.target = Target::TableName;
            }
        }
        "StandardAttributes" => scan.in_standard = true,
        "Synonym" if in_field => {
            scan.in_synonym = true;
            scan.lang = None;
        }
        _ => {
            if raw == "Type" {
                if in_field {
                    scan.in_type = true;
                } else if !scan.in_standard && scan.depth == 4 {
                    scan.in_root_type = true;
                }
            } else if raw == "ExtDimensionTypes" && !in_field && scan.depth == 4 {
                scan.target = Target::RootType;
            } else if raw.ends_with(":Type") || raw.ends_with(":TypeSet") {
                if in_field && scan.in_type {
                    scan.target = Target::FieldType;
                } else if scan.in_root_type {
                    scan.target = Target::RootType;
                }
            } else if scan.in_synonym && raw.ends_with(":lang") {
                scan.target = Target::Lang;
            } else if scan.in_synonym && raw.ends_with(":content") {
                scan.target = Target::Content;
            }
        }
    }
}

fn detail_text(scan: &mut DetailScan) {
    if scan.target == Target::Nothing {
        return;
    }
    let found = scan.text.trim().to_string();
    scan.text.clear();
    let target = scan.target;
    scan.target = Target::Nothing;
    if target == Target::Lang {
        scan.lang = Some(found);
        return;
    }
    if found.is_empty() {
        return;
    }
    match target {
        Target::FieldName => scan.name = Some(found),
        Target::TableName => {
            scan.table = Some(found);
            scan.expect_table = false;
        }
        Target::FieldType => scan.types.push(found),
        Target::RootType => scan.out.value_types.push(found),
        Target::Content => {
            if let Some(lang) = &scan.lang {
                set(&mut scan.labels, lang.as_str(), Json::String(found));
            }
        }
        _ => {}
    }
}

fn detail_end(scan: &mut DetailScan, raw: &str) {
    let local = local_name(raw);
    scan.depth = scan.depth.saturating_sub(1);
    if field_section(local).is_some() {
        finish_field(scan);
        scan.in_type = false;
        return;
    }
    match local {
        "TabularSection" => scan.table = None,
        "Synonym" => scan.in_synonym = false,
        "StandardAttributes" => scan.in_standard = false,
        _ => {
            if raw == "Type" {
                scan.in_type = false;
                scan.in_root_type = false;
            }
        }
    }
}

fn finish_field(scan: &mut DetailScan) {
    let section = match scan.field.take() {
        Some(section) => section,
        None => return,
    };
    let name = match scan.name.take() {
        Some(name) => name,
        None => return,
    };
    let labels = std::mem::replace(&mut scan.labels, Json::Object(Vec::new()));
    if section.is_empty() {
        scan.out.enums.push((name, labels));
        return;
    }
    let table = match &scan.table {
        Some(table) => table.clone(),
        None => String::new(),
    };
    let types = std::mem::take(&mut scan.types);
    scan.out.fields.push(XmlField {
        section,
        table,
        name,
        labels,
        types,
    });
}

/// Описания полей, разложенные по ключу «секция, таблица, имя»: последнее побеждает.
type FieldMap = std::collections::HashMap<String, XmlField>;

fn field_key(section: &str, table: &str, name: &str) -> String {
    format!("{section}\n{table}\n{name}")
}

fn annotate(fields: &mut FieldMap, section: &str, table: &str, rows: &mut Json) {
    let rows = match rows {
        Json::Array(rows) => rows,
        _ => return,
    };
    for row in rows.iter_mut() {
        let key = match str_of(row, "name") {
            Some(name) => field_key(section, table, name),
            None => continue,
        };
        let mut field = match fields.remove(&key) {
            Some(field) => field,
            None => continue,
        };
        if row.get("synonyms_xml").is_some() {
            continue;
        }
        set(row, "synonyms_xml", field.labels);
        let types = if field.types.len() == 1 {
            match field.types.pop() {
                Some(only) => Json::String(only),
                None => continue,
            }
        } else if field.types.is_empty() {
            continue;
        } else {
            crate::json::texts(&field.types)
        };
        set(row, "type_xml", types);
    }
}

const FIELD_SECTIONS: [&str; 5] = [
    "attributes",
    "addressing_attributes",
    "dimensions",
    "resources",
    "commands",
];

/// Дописать исходные подписи и типы полей. Копии объекта читаются основой вперёд:
/// следующая дополняет только то, чего не описали прежние.
pub fn add_xml_details(
    content: &str,
    target: &mut Json,
    sections: &[String],
) -> Result<(), String> {
    let header = check_header(content, target)?;
    let details = if target.get("attributes").is_some() {
        parse_details(content)
    } else {
        XmlDetails::default()
    };
    set_new(target, "synonyms_xml", header.labels);
    let attributes = match get_mut(target, "attributes") {
        Some(attributes) if attributes.as_object().is_some() => attributes,
        _ => return Ok(()),
    };
    let mut fields = FieldMap::new();
    for field in details.fields {
        let key = field_key(field.section, field.table.as_str(), field.name.as_str());
        fields.insert(key, field);
    }
    for section in FIELD_SECTIONS {
        if let Some(rows) = get_mut(attributes, section) {
            annotate(&mut fields, section, "", rows);
        }
    }
    if let Some(Json::Array(tables)) = get_mut(attributes, "tabular_sections") {
        for table in tables.iter_mut() {
            let name = match str_of(table, "name") {
                Some(name) => name.to_string(),
                None => continue,
            };
            if let Some(rows) = get_mut(table, "attributes") {
                annotate(&mut fields, "attributes", name.as_str(), rows);
            }
        }
    }
    add_enum_labels(attributes, details.enums, sections);
    add_value_types(attributes, details.value_types);
    Ok(())
}

fn add_enum_labels(attributes: &mut Json, enums: Vec<(String, Json)>, sections: &[String]) {
    let mut wanted = sections.is_empty();
    for section in sections {
        if section == "enum_synonyms" || section == "enum_values" {
            wanted = true;
        }
    }
    if enums.is_empty() || !wanted {
        return;
    }
    // У повторов внутри одного файла побеждает последний, между файлами — первый.
    let mut own = Json::Object(Vec::new());
    for (name, labels) in enums {
        set(&mut own, name.as_str(), labels);
    }
    set_new(attributes, "enum_synonyms_xml", Json::Object(Vec::new()));
    if let (Some(known), Json::Object(own)) = (get_mut(attributes, "enum_synonyms_xml"), own) {
        for (name, labels) in own {
            set_new(known, name.as_str(), labels);
        }
    }
}

fn add_value_types(attributes: &mut Json, types: Vec<String>) {
    if attributes.get("value_types").is_none() || types.is_empty() {
        return;
    }
    set_new(attributes, "value_types_xml", Json::Array(Vec::new()));
    if let Some(Json::Array(known)) = get_mut(attributes, "value_types_xml") {
        for value_type in types {
            let value_type = Json::String(value_type);
            if !known.contains(&value_type) {
                known.push(value_type);
            }
        }
    }
}

/// Описывают ли прочитанные копии всё, что есть в ответе.
pub fn is_fully_described(target: &Json, include_xml: bool) -> bool {
    let label = if include_xml {
        "synonyms_xml"
    } else {
        "synonym"
    };
    for table in section(target, "tabular_sections") {
        if table.get(label).is_none() {
            return false;
        }
    }
    if !include_xml {
        return true;
    }
    fields_without_xml(target).is_empty()
        && section(target, "value_types_xml").len() >= section(target, "value_types").len()
}

fn add_missing(rows: &[Json], prefix: &str, out: &mut Vec<String>) {
    for row in rows {
        if row.get("synonyms_xml").is_none() {
            if let Some(name) = str_of(row, "name") {
                out.push(format!("{prefix}{name}"));
            }
        }
    }
}

/// Поля, команды и значения перечисления, которых нет ни в одной копии описания.
pub fn fields_without_xml(target: &Json) -> Vec<String> {
    let mut out = Vec::new();
    let attributes = match target.get("attributes") {
        Some(attributes) => attributes,
        None => return out,
    };
    for section in FIELD_SECTIONS {
        add_missing(array_of(attributes, section), "", &mut out);
    }
    for value in array_of(attributes, "enum_values") {
        if let Some(name) = value.as_str() {
            let labelled = match attributes.get("enum_synonyms_xml") {
                Some(labels) => labels.get(name).is_some(),
                None => false,
            };
            if !labelled {
                out.push(name.to_string());
            }
        }
    }
    for table in array_of(attributes, "tabular_sections") {
        let prefix = format!("{}.", str_of(table, "name").unwrap_or(""));
        add_missing(array_of(table, "attributes"), prefix.as_str(), &mut out);
    }
    out
}
