//! Внешние обработки и отчёты: объекты вне состава конфигурации.
//!
//! Две раскладки: `<Папка>/<Имя>.xml` с корнем `<ExternalReport>` или
//! `<ExternalDataProcessor>` и каталогом `<Папка>/<Имя>/` — так их выгружает Конфигуратор;
//! `<Папка>/ExternalReport.json` (или `ExternalDataProcessor.json`) с описанием
//! `Reports|DataProcessors/<Имя>/<Имя>.xml` — разобранные `.erf` и `.epf`.
//!
//! Имена вида `ExternalReport.<Имя>` с объектами конфигурации не смешиваются. Если имя носят
//! несколько обработок, к каждой добавляется папка: `ExternalReport.<Имя> (<папка>)`.

use crate::common::{is_dump_folder, meta_type_of};
use crate::files::Repo;
use crate::harvest::damaged_file;
use crate::header::{self, Labels, labels_json};
use crate::modules::{form_dir, module_type_by_filename, property_id_by_type};
use crate::scan::RepoScan;
use crate::tables::Tables;
use crate::{object_links, object_xml, paths, templates, uuids};
use ci_base::form_bin::is_bsl_module;
use ci_base::index::Index;
use ci_bsl_base::nfc::nfc;
use ci_bsl_base::{BslData, MetadataModule, MetadataObject, key};
use std::collections::BTreeMap;

/// Файл, по которому узнаётся папка разобранной обработки, и вид объекта.
const MARKERS: [(&str, &str); 2] = [
    ("ExternalDataProcessor.json", "ExternalDataProcessor"),
    ("ExternalReport.json", "ExternalReport"),
];
/// Признак ли это разобранной внешней обработки.
pub fn is_marker(name: &str) -> bool {
    for (file, _) in MARKERS {
        if file == name {
            return true;
        }
    }
    false
}

/// Модуль объекта в разобранной обработке: лежит в самой папке, а не в `Ext`.
const UNPACKED_MODULE: &str = "ExternalDataProcessor.obj.bsl";
/// Корень описания стоит сразу за `<MetaDataObject …>`: дальше начала файла не ищем.
const HEAD_BYTES: usize = 4096;

/// Папка разобранной внешней обработки. Свой `Configuration.xml` областью выгрузки её не
/// делает: состава в нём нет.
pub fn is_unpacked_area(repo: &Repo, dir: &str) -> bool {
    for (file, _) in MARKERS {
        if repo.is_file(paths::join(dir, file).as_str()) {
            return true;
        }
    }
    false
}

/// Вид внешнего объекта из корня описания Конфигуратора.
fn external_root(repo: &Repo, path: &str) -> Option<&'static str> {
    let head = repo.head(path, HEAD_BYTES);
    let head = String::from_utf8_lossy(&head);
    for (_, kind) in MARKERS {
        if head.contains(format!("<{kind} ").as_str())
            || head.contains(format!("<{kind}>").as_str())
        {
            return Some(kind);
        }
    }
    None
}

/// Папка разобранной обработки: `DataProcessors` или `Reports`.
fn is_unpacked_folder(name: Option<&str>) -> bool {
    name == Some("DataProcessors") || name == Some("Reports")
}

/// Принадлежит ли каталог объекта (`<…>/<Имя>`, где лежат `Forms`, `Templates`, `Ext`)
/// внешней обработке.
pub fn is_external_object_dir(repo: &Repo, object_dir: &str) -> bool {
    let (parent, name) = match (paths::parent(object_dir), paths::file_name(object_dir)) {
        (Some(parent), Some(name)) => (parent, name),
        _ => return false,
    };
    let folder = paths::file_name(parent);
    if is_unpacked_folder(folder) {
        return match paths::parent(parent) {
            Some(area) => is_unpacked_area(repo, area),
            None => false,
        };
    }
    if meta_type_of(folder.unwrap_or("")).is_some() {
        return false;
    }
    external_root(
        repo,
        paths::join(parent, format!("{name}.xml").as_str()).as_str(),
    )
    .is_some()
}

/// Форма объекта конфигурации. Формы внешних обработок ведёт свой слой, под своими именами.
/// Форма вне папок видов ничья и тогда, когда описание обработки удалено. `dir` — папка формы.
pub fn is_config_form_dir(repo: &Repo, dir: &str) -> bool {
    let container = match paths::parent(dir) {
        Some(container) => container,
        None => return false,
    };
    if paths::file_name(container) == Some("CommonForms") {
        return true;
    }
    let object = match paths::parent(container) {
        Some(object) => object,
        None => return false,
    };
    let mut is_known = meta_type_of(paths::parent_name(object).unwrap_or("")).is_some();
    // Таблицы и кубы внешнего источника лежат внутри него.
    for part in object.split('/') {
        is_known = is_known || part == "ExternalDataSources";
    }
    is_known && !is_external_object_dir(repo, object)
}

/// Может ли XML в папке `folder` описывать внешнюю обработку: папки видов и содержимого
/// объектов отсеиваются сразу.
pub fn is_loose_folder(folder: &str) -> bool {
    match folder {
        "Subsystems" | "Forms" | "Templates" | "Commands" | "Form" => false,
        _ => !is_dump_folder(folder),
    }
}

/// Внешняя обработка или отчёт.
#[derive(Debug, Clone, PartialEq)]
pub struct External {
    pub kind: &'static str,
    /// Имя из описания, у повторов — с папкой в скобках.
    pub name: String,
    synonym: Option<String>,
    labels: Labels,
    descriptor: String,
    /// Каталог объекта: формы, макеты и модули.
    pub dir: String,
    /// Папка обработки: по ней различаются повторы.
    pub area: String,
    /// Модуль объекта вне каталога объекта (разобранная обработка).
    module: Option<String>,
    content: String,
}

impl External {
    fn read(repo: &Repo, descriptor: &str) -> Option<External> {
        let parent = paths::parent(descriptor)?;
        let is_unpacked = paths::file_name(parent) == paths::stem(descriptor)
            && is_unpacked_folder(paths::parent_name(parent));
        let (kind, dir, area) = if is_unpacked {
            let area = paths::parent(paths::parent(parent)?)?;
            let mut kind = None;
            for (file, known) in MARKERS {
                if kind.is_none() && repo.is_file(paths::join(area, file).as_str()) {
                    kind = Some(known);
                }
            }
            (kind?, parent, area)
        } else {
            let kind = external_root(repo, descriptor)?;
            (kind, paths::without_extension(descriptor), parent)
        };
        let content = repo.read(descriptor).ok()?;
        let header = header::parse(content.as_str())?;
        let module = paths::join(area, UNPACKED_MODULE);
        let has_module = is_unpacked && repo.is_file(module.as_str());
        Some(External {
            kind,
            name: nfc(header.name.as_str()),
            synonym: header.synonym,
            labels: header.labels,
            descriptor: descriptor.to_string(),
            dir: dir.to_string(),
            area: area.to_string(),
            module: if has_module { Some(module) } else { None },
            content,
        })
    }

    pub fn full_name(&self) -> String {
        format!("{}.{}", self.kind, self.name)
    }

    /// Владелец форм и модулей: вид во множественном числе, как у прочих объектов.
    pub fn owner_key(&self) -> String {
        format!("{}s.{}", self.kind, self.name)
    }
}

/// Внешние обработки по порядку путей. `loose` — XML вне папок видов.
pub fn discover(repo: &Repo, loose: &[String]) -> Vec<External> {
    let mut ordered: Vec<&str> = Vec::with_capacity(loose.len());
    for path in loose {
        ordered.push(path.as_str());
    }
    ordered.sort_by(|a, b| paths::compare(a, b));
    let mut found: Vec<External> = Vec::new();
    for path in ordered {
        if let Some(external) = External::read(repo, path) {
            found.push(external);
        }
    }
    let mut counts: BTreeMap<(&str, String), usize> = BTreeMap::new();
    for item in &found {
        *counts
            .entry((item.kind, key(item.name.as_str())))
            .or_insert(0) += 1;
    }
    for item in &mut found {
        if counts.get(&(item.kind, key(item.name.as_str()))).copied() > Some(1) {
            item.name = format!("{} ({})", item.name, nfc(item.area.as_str()));
        }
    }
    found
}

/// Слой внешних обработок: перечень, структура, связи, макеты и модули.
pub fn collect(
    repo: &Repo,
    index: &Index,
    scan: &RepoScan,
    tables: &mut Tables,
    data: &mut BslData,
) {
    let externals = discover(repo, &scan.loose_xmls);
    add_damage(repo, scan, &externals, data);
    if externals.is_empty() {
        return;
    }
    // Модули раскладываются по обработкам один раз: в выгрузке десятки тысяч файлов.
    let mut modules: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for item in &externals {
        modules.insert(item.dir.as_str(), Vec::new());
    }
    for path in &scan.bsl_files {
        let mut dir = paths::parent(path.as_str());
        while let Some(current) = dir {
            if let Some(list) = modules.get_mut(current) {
                list.push(path.as_str());
            }
            dir = paths::parent(current);
        }
    }
    for item in &externals {
        add_object(repo, item, tables, data);
        add_templates(repo, index, item, tables, data);
        if let Some(path) = &item.module {
            let id = uuids::object_uuid(item.content.as_str());
            let row = module_row(item, path.as_str(), item.owner_key(), "ObjectModule", id);
            if let Some(row) = row {
                tables.put_module(data, row);
            }
        }
        if let Some(paths) = modules.get(item.dir.as_str()) {
            for path in paths {
                if let Some(row) = inner_module(repo, item, path) {
                    tables.put_module(data, row);
                }
            }
        }
    }
}

/// Повреждённые описания обработок, их форм и макетов. Обработка с нечитаемой шапкой в `externals`
/// не попадает, поэтому описания проверяются все.
fn add_damage(repo: &Repo, scan: &RepoScan, externals: &[External], data: &mut BslData) {
    for path in &scan.loose_xmls {
        if let Some(kind) = external_root(repo, path.as_str()) {
            let owner = format!("{kind}.{}", nfc(paths::stem(path.as_str()).unwrap_or("")));
            data.parse_issues
                .extend(damaged_file(repo, path.as_str(), owner.as_str()));
        }
    }
    if externals.is_empty() {
        return;
    }
    for list in [&scan.form_descriptors, &scan.template_descriptors] {
        for path in list {
            let object = paths::parent(path.as_str()).and_then(paths::parent);
            for item in externals {
                if Some(item.dir.as_str()) == object {
                    let owner = item.full_name();
                    data.parse_issues
                        .extend(damaged_file(repo, path.as_str(), owner.as_str()));
                }
            }
        }
    }
}

fn add_object(repo: &Repo, item: &External, tables: &mut Tables, data: &mut BslData) {
    let full_name = item.full_name();
    let mut structure = object_xml::parse(item.content.as_str());
    let base = paths::without_extension(item.descriptor.as_str());
    let predefined = paths::join(base, "Ext/Predefined.xml");
    if repo.is_file(predefined.as_str()) {
        if let Ok(xml) = repo.read(predefined.as_str()) {
            structure.predefined = header::predefined_names(xml.as_str());
        }
    }
    let attributes_json = if structure.is_empty() {
        None
    } else {
        Some(structure.to_json().to_text())
    };
    tables.add_object(
        data,
        MetadataObject {
            full_name: full_name.clone(),
            meta_type: item.kind.to_string(),
            name: item.name.clone(),
            synonym: item.synonym.clone(),
            attributes_json,
            synonyms_json: labels_json(&item.labels),
            sub_config: item.area.clone(),
        },
    );
    for edge in object_links::parse(item.content.as_str()).unwrap_or_default() {
        let to_object = nfc(edge.to_object.as_str());
        tables.add_link(data, full_name.as_str(), to_object.as_str(), &edge);
    }
}

fn add_templates(
    repo: &Repo,
    index: &Index,
    item: &External,
    tables: &mut Tables,
    data: &mut BslData,
) {
    let dir = paths::join(item.dir.as_str(), "Templates");
    let owner = item.full_name();
    for entry in repo.list(dir.as_str()).unwrap_or_default() {
        let path = paths::join(dir.as_str(), entry.name.as_str());
        if paths::extension(path.as_str()) == Some("xml") && repo.is_file(path.as_str()) {
            let row = templates::row_of_owner(repo, index, path.as_str(), owner.as_str());
            if let Some(row) = row {
                tables.add_object(data, row);
            }
        }
    }
}

/// Строка модуля. `extension_name` — папка обработки, как у областей расширений.
fn module_row(
    item: &External,
    path: &str,
    object_name: String,
    module_type: &str,
    object_id: Option<String>,
) -> Option<MetadataModule> {
    Some(MetadataModule {
        full_name: format!("{object_name}.{module_type}"),
        object_name,
        module_type: module_type.to_string(),
        object_id: object_id?,
        property_id: property_id_by_type(module_type)?.to_string(),
        config_version: None,
        code_path: Some(path.to_string()),
        extension_name: Some(item.area.clone()),
    })
}

/// Модуль внутри каталога объекта: владелец, вид и идентификатор — по месту файла.
fn inner_module(repo: &Repo, item: &External, path: &str) -> Option<MetadataModule> {
    if !is_bsl_module(path) {
        return None;
    }
    let mut module_type = module_type_by_filename(paths::file_name(path)?)?;
    if module_type == "Module" && form_dir(path).is_some() {
        module_type = "FormModule";
    }
    let mut parts = paths::inside(path, item.dir.as_str())?.split('/');
    let (first, second, third) = (parts.next(), parts.next(), parts.next());
    let owner = item.owner_key();
    let (object_name, id) = match (first, second, third) {
        (Some("Forms"), Some(form), Some(_)) => {
            let descriptor = format!("{}/Forms/{form}.xml", item.dir);
            let id = match repo.read(descriptor.as_str()) {
                Ok(xml) => uuids::form_uuid(xml.as_str()),
                Err(_) => None,
            };
            (format!("{owner}.Form.{}", nfc(form)), id)
        }
        (Some("Commands"), Some(command), Some(_)) => (
            format!("{owner}.Command.{}", nfc(command)),
            uuids::command_uuids(item.content.as_str()).remove(command),
        ),
        _ => (owner, uuids::object_uuid(item.content.as_str())),
    };
    module_row(item, path, object_name, module_type, id)
}
