//! Разбор описаний объектов Конфигуратора: каждый файл читается один раз.

use crate::common::{object_full_name_any, structured_type, template_owner_from_path};
use crate::files::Repo;
use crate::header::{self, Header};
use crate::links::Edge;
use crate::scan::RepoScan;
use crate::structure::ObjectStructure;
use crate::{object_links, object_xml, paths, uuids};
use ci_bsl_base::MetadataParseIssue;
use ci_bsl_base::nfc::nfc;
use std::collections::BTreeMap;

/// Что взято из описания одного объекта.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObjectEntry {
    pub path: String,
    /// Полное имя по пути; пусто, если папка не из `OBJECT_FOLDERS`.
    pub full_name: String,
    /// `None` — шапка не распознана: синонима нет, но состав и связи остаются.
    pub header: Option<Header>,
    pub structure: ObjectStructure,
    pub edges: Vec<Edge>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Harvest {
    pub objects: Vec<ObjectEntry>,
    /// Путь и причина, по которой файл не прочитан.
    pub unreadable: Vec<(String, String)>,
    /// Повреждённые файлы, о которых структура объекта не говорит.
    pub damaged: Vec<MetadataParseIssue>,
    /// Путь описания объекта или формы → UUID.
    pub uuids: BTreeMap<String, String>,
    /// Путь описания объекта → UUID его команд по именам.
    pub commands: BTreeMap<String, BTreeMap<String, String>>,
}

impl Harvest {
    pub fn build(repo: &Repo, scan: &RepoScan) -> Harvest {
        let mut harvest = Harvest::default();
        for path in &scan.form_descriptors {
            let read = repo.read(path.as_str());
            if let Ok(xml) = &read {
                if let Some(uuid) = uuids::form_uuid(xml.as_str()) {
                    harvest.uuids.insert(path.clone(), uuid);
                }
            }
            if let Some(owner) = descriptor_owner(scan, path.as_str()) {
                harvest
                    .damaged
                    .extend(damaged_read(path.as_str(), owner.as_str(), &read));
            }
        }
        for path in &scan.template_descriptors {
            if let Some(owner) = descriptor_owner(scan, path.as_str()) {
                harvest
                    .damaged
                    .extend(damaged_file(repo, path.as_str(), owner.as_str()));
            }
        }
        for path in &scan.root_xmls {
            match repo.read(path.as_str()) {
                Ok(xml) => harvest.add_object(repo, path.as_str(), xml.as_str()),
                Err(reason) => harvest.unreadable.push((path.clone(), reason)),
            }
        }
        harvest
    }

    fn add_object(&mut self, repo: &Repo, path: &str, xml: &str) {
        if let Some(uuid) = uuids::object_uuid(xml) {
            self.uuids.insert(path.to_string(), uuid);
        }
        self.commands
            .insert(path.to_string(), uuids::command_uuids(xml));
        let mut entry = ObjectEntry {
            path: path.to_string(),
            full_name: structured_name(path).unwrap_or_default(),
            header: header::parse(xml),
            ..ObjectEntry::default()
        };
        if !entry.full_name.is_empty() {
            entry.structure = object_xml::parse(xml);
            if entry.structure.incomplete.is_none() {
                self.damaged
                    .extend(damaged_text(path, entry.full_name.as_str(), xml));
            }
            // Предопределённые элементы лежат рядом: `Catalogs/X/Ext/Predefined.xml`.
            let predefined = paths::join(paths::without_extension(path), "Ext/Predefined.xml");
            if repo.is_file(predefined.as_str()) {
                let owner = entry.full_name.as_str();
                let read = repo.read(predefined.as_str());
                self.damaged
                    .extend(damaged_read(predefined.as_str(), owner, &read));
                if let Ok(xml) = &read {
                    entry.structure.predefined = header::predefined_names(xml.as_str());
                }
            }
            entry.edges = object_links::parse(xml).unwrap_or_default();
        } else if let Some((_, owner)) = object_full_name_any(path) {
            self.damaged.extend(damaged_text(path, owner.as_str(), xml));
        }
        self.objects.push(entry);
    }
}

/// Запись о файле, который разобран не до конца. Разборщик берёт из него, что смог, а то и ничего.
pub fn damaged_text(path: &str, owner: &str, xml: &str) -> Option<MetadataParseIssue> {
    let reason = ci_xml::damage(xml)?;
    Some(issue(
        path,
        owner,
        format!("файл повреждён: {reason}; данные по нему неполны"),
    ))
}

/// То же для файла, который ещё не читали; непрочитанный - тоже повреждённый.
pub fn damaged_file(repo: &Repo, path: &str, owner: &str) -> Option<MetadataParseIssue> {
    damaged_read(path, owner, &repo.read(path))
}

/// Объект, которому принадлежит форма или макет с описанием `path`, если это выгрузка.
fn descriptor_owner(scan: &RepoScan, path: &str) -> Option<String> {
    scan.sub_root_of(path)?;
    template_owner_from_path(path)
}

/// То же для прочитанного файла.
pub fn damaged_read(
    path: &str,
    owner: &str,
    read: &Result<String, String>,
) -> Option<MetadataParseIssue> {
    match read {
        Ok(xml) => damaged_text(path, owner, xml.as_str()),
        Err(reason) => Some(issue(path, owner, format!("файл не прочитан: {reason}"))),
    }
}

fn issue(path: &str, owner: &str, message: String) -> MetadataParseIssue {
    MetadataParseIssue {
        path: path.to_string(),
        layer: "object".to_string(),
        owner: owner.to_string(),
        message,
    }
}

/// Полное имя объекта, состав которого разбирают. Регистр расширения не важен.
pub fn structured_name(path: &str) -> Option<String> {
    let meta_type = structured_type(paths::parent_name(path)?)?;
    let name = nfc(paths::stem(path)?);
    Some(format!("{meta_type}.{name}"))
}
