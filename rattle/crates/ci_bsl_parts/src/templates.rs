//! Паспорта макетов объектов: строки `metadata_objects` вида `Template`
//! (`index_object_templates` и `template_row_from_edt`).

use crate::edt::MdoTemplate;
use crate::paths;
use crate::scan::Scan;
use crate::tags;
use ci_base::index::Index;
use ci_bsl_base::{BslData, MetadataObject};
use ci_bsl_meta::templates::content_file;
use ci_json::Json;
use ci_xml::{Event, Reader};
use std::collections::HashSet;

const NO_CONTENT: &str = "у макета нет файла содержимого в выгрузке — есть только его описание";
const SPREADSHEET: &str = "табличный документ (.mxlx / .mxl) в индекс не берётся: \
     печатные формы доходят до 79 МБ, искать по разметке ячеек нечего; \
     сам макет существует";
const BINARY: &str = "содержимое макета двоичное (внешняя компонента, двоичные данные) — \
     в индекс не берётся; сам макет существует";
const TOO_BIG: &str = "содержимое макета не проиндексировано: файл превышает предел размера \
     текстового файла (настройка max_file_size) — поиск по его тексту \
     работать не будет, сам макет существует";

#[derive(Debug, Clone, PartialEq)]
pub struct TemplateRow {
    pub full_name: String,
    pub name: String,
    pub synonym: Option<String>,
    pub owner_full_name: String,
    pub template_type: Option<String>,
    /// Файл содержимого от корня репозитория и его размер.
    pub content: Option<(String, u64)>,
}

/// Файл `Template.<что угодно>` в папке, подходящий виду макета.
pub fn content_in_dir(scan: &Scan, dir: &str, template_type: Option<&str>) -> Option<String> {
    let path = content_file(&scan.repo, scan.inner(dir), template_type)?;
    Some(scan.repo.full(path.as_str()))
}

fn content_of(scan: &Scan, dir: &str, template_type: Option<&str>) -> Option<(String, u64)> {
    let path = content_in_dir(scan, dir, template_type)?;
    let size = scan.size(path.as_str())?;
    Some((paths::relative(scan.root.as_str(), path.as_str()), size))
}

pub fn row_from_edt(
    scan: &Scan,
    owner: &str,
    object_dir: &str,
    template: MdoTemplate,
) -> TemplateRow {
    let inner = format!("Templates/{}", template.name);
    let dir = paths::join(object_dir, inner.as_str());
    let content = content_of(scan, dir.as_str(), Some(template.template_type.as_str()));
    TemplateRow {
        full_name: format!("{}.Template.{}", owner, template.name),
        name: template.name,
        synonym: template.synonym,
        owner_full_name: owner.to_string(),
        template_type: Some(template.template_type),
        content,
    }
}

/// Шапка объекта Конфигуратора: вид, имя, русский синоним или первый непустой.
/// Состав (`<ChildObjects>`) не читается. Признаки ожидания независимы, как в
/// оригинале: если тег не закрыт, ждать могут сразу несколько значений.
pub fn parse_header(content: &str) -> Option<(String, String, Option<String>)> {
    let mut reader = Reader::new(content);
    let mut depth = 0usize;
    let mut meta_type: Option<String> = None;
    let mut name: Option<String> = None;
    let mut synonym: Option<String> = None;
    let mut in_synonym = false;
    let mut synonym_done = false;
    let mut lang = String::new();
    let mut want_name = false;
    let mut want_lang = false;
    let mut want_content = false;
    let mut text = String::new();
    loop {
        match reader.next() {
            Ok(Event::Start { name: tag, .. }) => {
                depth += 1;
                let local = tags::first_local(tag.as_str());
                if meta_type.is_none() && depth == 2 && local != "MetaDataObject" {
                    meta_type = Some(local.to_string());
                }
                if local == "ChildObjects" {
                    break;
                }
                if local == "Name" && name.is_none() && !in_synonym {
                    want_name = true;
                } else if local == "Synonym" && !synonym_done && !in_synonym {
                    in_synonym = true;
                } else if in_synonym && local == "lang" {
                    want_lang = true;
                } else if in_synonym && local == "content" {
                    want_content = true;
                }
            }
            Ok(Event::Text(part)) => {
                if want_name || want_lang || want_content {
                    text.push_str(part.as_str());
                }
            }
            Ok(Event::End { name: tag }) => {
                let value = tags::trimmed(text.as_str());
                text.clear();
                if want_name {
                    if !value.is_empty() {
                        name = Some(value);
                    }
                    want_name = false;
                } else if want_lang {
                    lang = value;
                    want_lang = false;
                } else if want_content {
                    if !value.is_empty() && (lang.as_str() == "ru" || synonym.is_none()) {
                        synonym = Some(value);
                    }
                    lang.clear();
                    want_content = false;
                }
                depth = depth.saturating_sub(1);
                if in_synonym && tags::first_local(tag.as_str()) == "Synonym" {
                    in_synonym = false;
                    synonym_done = true;
                }
            }
            Ok(Event::Empty { .. }) => {
                want_name = false;
                want_lang = false;
                want_content = false;
                text.clear();
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
        if meta_type.is_some() && name.is_some() && synonym_done {
            break;
        }
    }
    Some((meta_type?, name?, synonym))
}

/// Паспорт по описанию `<Вид>/<Объект>/Templates/<Имя>.xml`.
pub fn row_from_path(scan: &Scan, path: &str) -> Option<TemplateRow> {
    let owner_full_name = paths::template_owner(path)?;
    let content = match scan.read_text(path) {
        Ok(content) => content,
        Err(_) => return None,
    };
    let (meta_type, name, synonym) = parse_header(content.as_str())?;
    if meta_type.as_str() != "Template" {
        return None;
    }
    let folder = paths::join(paths::parent(path)?, paths::stem(path));
    let template_type = tags::template_type(content.as_str());
    let dir = paths::join(folder.as_str(), "Ext");
    Some(TemplateRow {
        full_name: format!("{owner_full_name}.Template.{name}"),
        name,
        synonym,
        owner_full_name,
        content: content_of(scan, dir.as_str(), template_type.as_deref()),
        template_type,
    })
}

/// Паспорта выгрузки Конфигуратора. При одинаковом полном имени остаётся
/// первый: области по порядку, внутри области — по пути.
pub fn collect(scan: &Scan) -> Vec<TemplateRow> {
    let mut ranked: Vec<(usize, &str)> = Vec::new();
    for path in &scan.templates {
        ranked.push((
            scan.area_of(path.as_str()).unwrap_or(usize::MAX),
            path.as_str(),
        ));
    }
    ranked.sort_by(|a: &(usize, &str), b: &(usize, &str)| {
        a.0.cmp(&b.0).then(paths::compare(a.1, b.1))
    });
    let mut rows: Vec<TemplateRow> = Vec::new();
    for (_, path) in ranked {
        if let Some(row) = row_from_path(scan, path) {
            rows.push(row);
        }
    }
    rows
}

/// Почему содержимого нет в индексе: по расширению файла.
fn note_for(row: &TemplateRow) -> &'static str {
    let path = match &row.content {
        Some((path, _)) => path.to_lowercase(),
        None => return NO_CONTENT,
    };
    let extension = path.rsplit('.').next().unwrap_or("");
    match extension {
        "xml" | "txt" | "html" | "htm" | "json" | "css" | "js" | "dcs" => TOO_BIG,
        "mxlx" | "mxl" => SPREADSHEET,
        _ => BINARY,
    }
}

/// Колонка `attributes_json` паспорта, ключи по возрастанию.
pub fn passport_json(row: &TemplateRow, index: &Index) -> String {
    let indexed = match &row.content {
        Some((path, _)) => index.file(path.as_str()).is_some(),
        None => false,
    };
    let mut fields: Vec<(String, Json)> = vec![
        (
            "owner".to_string(),
            Json::text(row.owner_full_name.as_str()),
        ),
        ("content_indexed".to_string(), Json::Bool(indexed)),
    ];
    if let Some(kind) = &row.template_type {
        fields.push(("template_type".to_string(), Json::text(kind.as_str())));
    }
    if let Some((path, size)) = &row.content {
        fields.push(("content_file".to_string(), Json::text(path.as_str())));
        let size = i64::try_from(*size).unwrap_or(i64::MAX);
        fields.push(("content_size_bytes".to_string(), Json::Int(size)));
    }
    if !indexed {
        fields.push(("content_note".to_string(), Json::text(note_for(row))));
    }
    let mut passport = Json::Object(fields);
    passport.sort_keys();
    passport.to_text()
}

/// Записывает паспорта в перечень объектов. Уже занятые полные имена не трогает.
pub fn store(rows: Vec<TemplateRow>, index: &Index, data: &mut BslData) {
    let mut known: HashSet<String> = HashSet::new();
    for object in &data.objects {
        known.insert(object.full_name.clone());
    }
    for row in rows {
        if !known.insert(row.full_name.clone()) {
            continue;
        }
        let passport = passport_json(&row, index);
        data.objects.push(MetadataObject {
            full_name: row.full_name,
            meta_type: "Template".to_string(),
            name: row.name,
            synonym: row.synonym,
            attributes_json: Some(passport),
            synonyms_json: None,
            sub_config: String::new(),
        });
    }
}
