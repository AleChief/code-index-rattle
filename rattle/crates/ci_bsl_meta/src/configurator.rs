//! Таблицы по выгрузке Конфигуратора: фазы в порядке оригинала.

use crate::common::{
    OBJECT_FOLDERS, extension_name, is_own_extension_object, object_full_name_any,
    object_sub_config, plural_folder, subsystem_full_name,
};
use crate::dump_info;
use crate::files::Repo;
use crate::harvest::{Harvest, damaged_file, structured_name};
use crate::header::{self, labels_json};
use crate::scan::RepoScan;
use crate::structure::ObjectStructure;
use crate::tables::Tables;
use crate::{configuration, externals, modules, paths, templates};
use ci_base::index::Index;
use ci_bsl_base::nfc::nfc;
use ci_bsl_base::{BslData, ConfigManifest, MetadataObject, MetadataParseIssue};
use std::collections::BTreeMap;

pub fn collect(repo: &Repo, index: &Index, scan: &RepoScan, data: &mut BslData) {
    let mut tables = Tables::default();
    let harvest = Harvest::build(repo, scan);
    // Описания области: папка вида → номера объектов в разборе.
    let mut by_dir: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for at in 0..harvest.objects.len() {
        if let Some(dir) = paths::parent(harvest.objects[at].path.as_str()) {
            by_dir.entry(dir).or_default().push(at);
        }
    }
    // Структурные объекты: области по порядку, внутри — папки по порядку перечня.
    let mut structured: Vec<usize> = Vec::new();
    for root in &scan.sub_roots {
        for (folder, _) in OBJECT_FOLDERS {
            if let Some(found) = by_dir.get(paths::join(root.as_str(), folder).as_str()) {
                structured.extend_from_slice(found);
            }
        }
    }
    add_objects(repo, scan, &mut tables, data);
    add_nested_subsystems(repo, scan, &mut tables, data);
    for &at in &structured {
        let entry = &harvest.objects[at];
        for edge in &entry.edges {
            let to_object = nfc(edge.to_object.as_str());
            tables.add_link(data, entry.full_name.as_str(), to_object.as_str(), edge);
        }
    }
    add_parse_issues(repo, scan, &harvest, data);
    fill_attributes(&harvest, &structured, &tables, data);
    fill_synonyms(repo, scan, &harvest, &tables, data);
    for row in templates::configurator_rows(repo, index, scan) {
        tables.add_object(data, row);
    }
    add_modules_and_manifest(repo, scan, &harvest, &mut tables, data);
    externals::collect(repo, index, scan, &mut tables, data);
}

/// Перечень объектов области взят не целиком: дальше инструменты отвечали бы «такого объекта нет».
fn add_list_issue(path: &str, root: &str, reason: String, data: &mut BslData) {
    data.parse_issues.push(MetadataParseIssue {
        path: path.to_string(),
        layer: "configuration".to_string(),
        owner: extension_name(root),
        message: format!("перечень объектов прочитан не целиком: {reason}"),
    });
}

/// Перечень объектов из оглавлений всех областей.
fn add_objects(repo: &Repo, scan: &RepoScan, tables: &mut Tables, data: &mut BslData) {
    for root in &scan.sub_roots {
        let path = paths::join(root.as_str(), "Configuration.xml");
        let objects = match repo.read(path.as_str()) {
            Ok(xml) => {
                if let Some(reason) = ci_xml::damage(xml.as_str()) {
                    add_list_issue(path.as_str(), root.as_str(), reason, data);
                }
                configuration::parse(xml.as_str()).unwrap_or_default()
            }
            Err(reason) => {
                add_list_issue(path.as_str(), root.as_str(), reason, data);
                continue;
            }
        };
        let is_base = extension_name(root.as_str()).is_empty();
        for object in objects {
            let mut sub_config = String::new();
            if !is_base {
                if let Some(folder) = plural_folder(object.meta_type.as_str()) {
                    sub_config =
                        object_sub_config(repo, &scan.sub_roots, folder, object.name.as_str());
                }
            }
            let name = nfc(object.name.as_str());
            tables.add_object(
                data,
                MetadataObject {
                    full_name: format!("{}.{}", object.meta_type, name),
                    meta_type: object.meta_type,
                    name,
                    sub_config,
                    ..MetadataObject::default()
                },
            );
        }
    }
}

/// Подсистемы области с полными именами по цепочке родителей.
fn subsystems_of<'a>(scan: &'a RepoScan, root: &str) -> Vec<(&'a str, String)> {
    let dir = paths::join(root, "Subsystems");
    let mut found: Vec<(&str, String)> = Vec::new();
    for path in &scan.nested_subsystems {
        if let Some(full_name) = subsystem_full_name(dir.as_str(), path.as_str()) {
            found.push((path.as_str(), full_name));
        }
    }
    found
}

/// В оглавлении только подсистемы верхнего уровня; вложенные лежат деревом.
fn add_nested_subsystems(repo: &Repo, scan: &RepoScan, tables: &mut Tables, data: &mut BslData) {
    for root in &scan.sub_roots {
        for (path, full_name) in subsystems_of(scan, root.as_str()) {
            let mut sub_config = String::new();
            // Верхние подсистемы ведёт состав в `Configuration.xml`, как и остальные объекты:
            // файл убранной из состава объекта не заводит.
            if !full_name.contains(".Subsystem.") {
                continue;
            }
            if let Some(area) = scan.sub_root_of(path) {
                let extension = extension_name(area);
                if !extension.is_empty() {
                    if let Ok(xml) = repo.read(path) {
                        if is_own_extension_object(repo, area, xml.as_str()) {
                            sub_config = extension;
                        }
                    }
                }
            }
            tables.add_object(
                data,
                MetadataObject {
                    full_name,
                    meta_type: "Subsystem".to_string(),
                    name: nfc(paths::stem(path).unwrap_or("")),
                    sub_config,
                    ..MetadataObject::default()
                },
            );
        }
    }
}

/// Файлы, разобранные не до конца, затем непрочитанные, затем те, о которых оригинал молчит.
fn add_parse_issues(repo: &Repo, scan: &RepoScan, harvest: &Harvest, data: &mut BslData) {
    for entry in &harvest.objects {
        if let Some(reason) = &entry.structure.incomplete {
            data.parse_issues.push(MetadataParseIssue {
                path: entry.path.clone(),
                layer: "object".to_string(),
                owner: entry.full_name.clone(),
                message: reason.clone(),
            });
        }
    }
    for (path, reason) in &harvest.unreadable {
        let owner = match structured_name(path.as_str()) {
            Some(owner) => Some(owner),
            None => object_full_name_any(path.as_str()).map(|(_, name)| name),
        };
        if let Some(owner) = owner {
            data.parse_issues.push(MetadataParseIssue {
                path: path.clone(),
                layer: "object".to_string(),
                owner,
                message: format!("файл объекта не прочитан: {reason}"),
            });
        }
    }
    data.parse_issues.extend_from_slice(&harvest.damaged);
    for root in &scan.sub_roots {
        for (path, full_name) in subsystems_of(scan, root.as_str()) {
            // Верхние подсистемы уже проверены вместе с остальными объектами.
            if full_name.contains(".Subsystem.") {
                data.parse_issues
                    .extend(damaged_file(repo, path, full_name.as_str()));
            }
        }
    }
    for path in &scan.exchange_content {
        let plan = paths::parent(path.as_str()).and_then(paths::parent_name);
        let owner = format!("ExchangePlan.{}", nfc(plan.unwrap_or("")));
        data.parse_issues
            .extend(damaged_file(repo, path.as_str(), owner.as_str()));
    }
}

/// Состав объекта, слитый по всем областям: расширение только дополняет основу.
fn fill_attributes(harvest: &Harvest, structured: &[usize], tables: &Tables, data: &mut BslData) {
    let mut merged: BTreeMap<&str, ObjectStructure> = BTreeMap::new();
    for &at in structured {
        let entry = &harvest.objects[at];
        if entry.structure.is_empty() {
            continue;
        }
        match merged.get_mut(entry.full_name.as_str()) {
            Some(known) => known.merge_from(&entry.structure),
            None => {
                merged.insert(entry.full_name.as_str(), entry.structure.clone());
            }
        }
    }
    for (full_name, structure) in merged {
        if let Some(row) = tables.object(data, full_name) {
            row.attributes_json = Some(structure.to_json().to_text());
        }
    }
}

/// Синоним и подписи — из первой копии объекта, где синоним есть.
fn fill_synonyms(
    repo: &Repo,
    scan: &RepoScan,
    harvest: &Harvest,
    tables: &Tables,
    data: &mut BslData,
) {
    let mut by_area: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for at in 0..harvest.objects.len() {
        if let Some(area) = scan.sub_root_of(harvest.objects[at].path.as_str()) {
            by_area.entry(area).or_default().push(at);
        }
    }
    let none: Vec<usize> = Vec::new();
    let mut found: BTreeMap<String, (String, Option<String>)> = BTreeMap::new();
    for root in &scan.sub_roots {
        for &at in by_area.get(root.as_str()).unwrap_or(&none) {
            if let Some(header) = &harvest.objects[at].header {
                let full_name = format!("{}.{}", header.meta_type, header.name);
                if let Some(synonym) = &header.synonym {
                    found
                        .entry(full_name)
                        .or_insert((synonym.clone(), labels_json(&header.labels)));
                }
            }
        }
        // У тёзок из разных разделов шапка одинаковая, поэтому имя — по пути.
        for (path, full_name) in subsystems_of(scan, root.as_str()) {
            let xml = match repo.read(path) {
                Ok(xml) => xml,
                Err(_) => continue,
            };
            if let Some(header) = header::parse(xml.as_str()) {
                if let Some(synonym) = header.synonym {
                    found
                        .entry(full_name)
                        .or_insert((synonym, labels_json(&header.labels)));
                }
            }
        }
    }
    for (full_name, (synonym, labels)) in found {
        if let Some(row) = tables.object(data, full_name.as_str()) {
            row.synonym = Some(synonym);
            row.synonyms_json = labels;
        }
    }
}

/// Модули с версиями и опись выгрузки: `ConfigDumpInfo.xml` читается один раз.
fn add_modules_and_manifest(
    repo: &Repo,
    scan: &RepoScan,
    harvest: &Harvest,
    tables: &mut Tables,
    data: &mut BslData,
) {
    let mut versions: Vec<BTreeMap<String, String>> = Vec::new();
    // Ключ описи — область и имя; побеждает первая строка. Порядок — по ключу:
    // у таблицы оригинала нет своей нумерации строк.
    let mut manifest: BTreeMap<(String, String), String> = BTreeMap::new();
    for root in &scan.sub_roots {
        let area = extension_name(root.as_str());
        let mut area_versions: BTreeMap<String, String> = BTreeMap::new();
        let rows = match dump_info::read_area(repo, root.as_str()) {
            Ok(rows) => rows,
            // Перечень объектов от описи не зависит, теряются только их версии.
            Err(message) => {
                data.parse_issues.push(MetadataParseIssue {
                    path: paths::join(root.as_str(), "ConfigDumpInfo.xml"),
                    layer: "manifest".to_string(),
                    owner: area.clone(),
                    message,
                });
                Vec::new()
            }
        };
        for row in rows {
            if let (Some(id), Some(version)) = (row.id, &row.version) {
                if !id.contains('.') {
                    area_versions.insert(id, version.clone());
                }
            }
            if let Some(name) = row.name {
                manifest
                    .entry((area.clone(), name))
                    .or_insert(row.version.unwrap_or_default());
            }
        }
        versions.push(area_versions);
    }
    for row in modules::configurator_rows(repo, scan, harvest, &versions) {
        tables.put_module(data, row);
    }
    for ((area, full_name), config_version) in manifest {
        data.manifest.push(ConfigManifest {
            area,
            full_name,
            config_version,
        });
    }
}
