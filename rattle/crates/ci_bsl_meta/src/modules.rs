//! Перечень модулей BSL с идентификаторами для отладчика 1С.

use crate::common::{extension_name, form_owner_from_dir, in_extension_dir, meta_type_of};
use crate::externals::{is_config_form_dir, is_external_object_dir};
use crate::files::Repo;
use crate::harvest::Harvest;
use crate::scan::RepoScan;
use crate::uuids::{self, MdoUuids};
use crate::{edt, paths};
use ci_base::form_bin::is_form_bin;
use ci_bsl_base::MetadataModule;
use ci_bsl_base::nfc::nfc;
use std::collections::BTreeMap;

/// Тип модуля по имени файла. Прочие `.bsl` в перечень не попадают.
pub fn module_type_by_filename(name: &str) -> Option<&'static str> {
    match name {
        "ObjectModule.bsl" => Some("ObjectModule"),
        "ManagerModule.bsl" => Some("ManagerModule"),
        "RecordSetModule.bsl" => Some("RecordSetModule"),
        "ValueManagerModule.bsl" => Some("ValueManagerModule"),
        "CommandModule.bsl" => Some("CommandModule"),
        // У обычной формы модуль лежит внутри контейнера.
        "Module.bsl" | "Form.bin" => Some("Module"),
        "ManagedApplicationModule.bsl" => Some("ManagedApplicationModule"),
        "SessionModule.bsl" => Some("SessionModule"),
        "ExternalConnectionModule.bsl" => Some("ExternalConnectionModule"),
        "OrdinaryApplicationModule.bsl" => Some("OrdinaryApplicationModule"),
        _ => None,
    }
}

/// Идентификатор вида модуля в протоколе отладки: константы платформы.
pub fn property_id_by_type(module_type: &str) -> Option<&'static str> {
    match module_type {
        "ObjectModule" => Some("a637f77f-3840-441d-a1c3-699c8c5cb7e0"),
        "ManagerModule" => Some("d1b64a2c-8078-4982-8190-8f81aefda192"),
        "FormModule" => Some("32e087ab-1491-49b6-aba7-43571b41ac2b"),
        "RecordSetModule" => Some("9f36fd70-4bf4-47f6-b235-935f73aab43f"),
        "CommandModule" => Some("078a6af8-d22c-4248-9c33-7e90075a3d2c"),
        "ValueManagerModule" => Some("3e58c91f-9aaa-4f42-8999-4baf33907b75"),
        "Module" => Some("d5963243-262e-4398-b4d7-fb16d06484f6"),
        "ManagedApplicationModule" => Some("d22e852a-cf8a-4f77-8ccb-3548e7792bea"),
        "SessionModule" => Some("9b7bbbae-9771-46f2-9e4d-2489e0ffc702"),
        "ExternalConnectionModule" => Some("a4a9c1e2-1e54-4c7f-af06-4ca341198fac"),
        "OrdinaryApplicationModule" => Some("a78d9ce3-4e0c-48d5-9863-ae7342eedf94"),
        _ => None,
    }
}

/// Виды, у которых модуль зовётся `Module.bsl`, как у формы.
fn has_plain_module(folder: &str) -> bool {
    match folder {
        "CommonModules" | "HTTPServices" | "WebServices" | "IntegrationServices" | "Bots" => true,
        _ => false,
    }
}

/// Сегмент пути с конца: 0 — сам файл.
fn from_end<'a>(parts: &[&'a str], at: usize) -> &'a str {
    if at < parts.len() {
        parts[parts.len() - 1 - at]
    } else {
        ""
    }
}

/// Папка формы по пути её модуля и признак раскладки EDT. Разбор идёт с конца:
/// `Forms` бывает и именем объекта, и папкой над выгрузкой.
pub fn form_dir(path: &str) -> Option<(&str, bool)> {
    if is_form_bin(path) {
        let dir = paths::parent(paths::parent(path)?)?;
        return match paths::parent_name(dir)? {
            "Forms" | "CommonForms" => Some((dir, false)),
            _ => None,
        };
    }
    if paths::file_name(path)? != "Module.bsl" {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        parts.push(part);
    }
    let folder = from_end(&parts, 1);
    let above = from_end(&parts, 2);
    let plain = paths::parent(path)?;
    let (dir, edt) = if folder == "Form" && above == "Ext" {
        // `<Форма>/Ext/Form/Module.bsl` — раскладка Конфигуратора.
        (paths::parent(paths::parent(plain)?)?, false)
    } else if folder == "Ext" && (above == "Forms" || above == "CommonForms") {
        // Либо форма EDT по имени `Ext`, либо общий модуль или сервис по имени
        // `Forms`: в пользу формы говорит папка вида перед объектом.
        let object = from_end(&parts, 3);
        let before = from_end(&parts, 4);
        let is_type = meta_type_of(before).is_some();
        let external = match before {
            "Tables" | "Cubes" | "DimensionTables" => true,
            _ => false,
        };
        let from_src = is_type && from_end(&parts, 5) == "src";
        let service = object == "IntegrationServices" || object == "Bots";
        let is_form = above == "Forms" && (from_src || (service && (is_type || external)));
        if has_plain_module(object) && !is_form {
            return None;
        }
        (plain, true)
    } else {
        (plain, true)
    };
    match paths::parent_name(dir)? {
        "Forms" | "CommonForms" => Some((dir, edt)),
        _ => None,
    }
}

/// Откуда взять имя и UUID владельца модуля.
struct Owner {
    /// `Catalogs.Товары`, `Catalogs.Товары.Form.Элемент`, `Catalogs.Товары.Command.Печать`.
    name: String,
    uuid: Option<String>,
}

/// Идентификаторы, которых нет в общем разборе: каждый файл читается один раз.
#[derive(Default)]
struct Extra {
    objects: BTreeMap<String, Option<String>>,
    commands: BTreeMap<String, BTreeMap<String, String>>,
}

impl Extra {
    fn uuid(
        &mut self,
        repo: &Repo,
        harvest: &Harvest,
        path: &str,
        is_form: bool,
    ) -> Option<String> {
        if let Some(uuid) = harvest.uuids.get(path) {
            if !uuid.is_empty() {
                return Some(uuid.clone());
            }
        }
        if let Some(known) = self.objects.get(path) {
            return known.clone();
        }
        let uuid = match repo.read(path) {
            Ok(xml) if is_form => uuids::form_uuid(xml.as_str()),
            Ok(xml) => uuids::object_uuid(xml.as_str()),
            Err(_) => None,
        };
        self.objects.insert(path.to_string(), uuid.clone());
        uuid
    }

    fn command(
        &mut self,
        repo: &Repo,
        harvest: &Harvest,
        path: &str,
        name: &str,
    ) -> Option<String> {
        if let Some(commands) = harvest.commands.get(path) {
            return commands.get(name).cloned();
        }
        if !self.commands.contains_key(path) {
            let commands = match repo.read(path) {
                Ok(xml) => uuids::command_uuids(xml.as_str()),
                Err(_) => BTreeMap::new(),
            };
            self.commands.insert(path.to_string(), commands);
        }
        match self.commands.get(path) {
            Some(commands) => commands.get(name).cloned(),
            None => None,
        }
    }
}

/// Форма: UUID — в описании рядом с папкой формы, а без него — в `Form.xml`.
fn form_owner(repo: &Repo, harvest: &Harvest, extra: &mut Extra, dir: &str) -> Option<Owner> {
    if !is_config_form_dir(repo, dir) {
        return None;
    }
    let (object, form) = form_owner_from_dir(dir)?;
    let container = paths::parent(dir)?;
    let name = if paths::file_name(container)? == "CommonForms" {
        object
    } else {
        format!("{object}.Form.{form}")
    };
    for path in [
        paths::join(container, format!("{form}.xml").as_str()),
        paths::join(dir, "Ext/Form.xml"),
        paths::join(dir, "Form.xml"),
    ] {
        if repo.is_file(path.as_str()) {
            let uuid = extra.uuid(repo, harvest, path.as_str(), true);
            return Some(Owner { name, uuid });
        }
    }
    None
}

/// Команда объекта: `<Объект>/Commands/<Имя>/[Ext/]CommandModule.bsl`. Своего
/// файла у неё нет, UUID записан в описании объекта. Общие команды — не здесь.
fn command_owner(repo: &Repo, harvest: &Harvest, extra: &mut Extra, path: &str) -> Option<Owner> {
    let mut dir = paths::parent(path)?;
    if paths::file_name(dir)? == "Ext" {
        let upper = paths::parent(dir)?;
        if paths::parent_name(upper)? == "Commands" {
            dir = upper;
        }
    }
    let commands = paths::parent(dir)?;
    if paths::file_name(commands)? != "Commands" {
        return None;
    }
    let object = paths::parent(commands)?;
    if is_external_object_dir(repo, object) {
        return None;
    }
    let owner = paths::file_name(object)?;
    let folder = paths::parent_name(object)?;
    let command = paths::file_name(dir)?;
    let xml = paths::join(paths::parent(object)?, format!("{owner}.xml").as_str());
    if !repo.is_file(xml.as_str()) {
        return None;
    }
    Some(Owner {
        name: format!("{folder}.{owner}.Command.{command}"),
        uuid: extra.command(repo, harvest, xml.as_str(), command),
    })
}

/// Обычный объект: `<Папка>/<Имя>/[Ext/]<Модуль>.bsl` описан в `<Папка>/<Имя>.xml`.
fn object_owner(repo: &Repo, harvest: &Harvest, extra: &mut Extra, path: &str) -> Option<Owner> {
    let own = paths::parent(path)?;
    let mut dirs: Vec<&str> = Vec::new();
    if paths::file_name(own)? == "Ext" {
        dirs.push(paths::parent(own)?);
    }
    dirs.push(own);
    for dir in dirs {
        let name = paths::file_name(dir)?;
        let folder = paths::parent_name(dir)?;
        let xml = format!("{}.xml", paths::without_extension(dir));
        if repo.is_file(xml.as_str()) {
            // Модули внешних обработок ведёт свой слой.
            if is_external_object_dir(repo, dir) {
                return None;
            }
            return Some(Owner {
                name: format!("{folder}.{name}"),
                uuid: extra.uuid(repo, harvest, xml.as_str(), false),
            });
        }
    }
    None
}

fn configurator_row(
    repo: &Repo,
    harvest: &Harvest,
    extra: &mut Extra,
    versions: &BTreeMap<String, String>,
    area: &str,
    path: &str,
) -> Option<MetadataModule> {
    let mut module_type = module_type_by_filename(paths::file_name(path)?)?;
    let form = match form_dir(path) {
        Some((dir, _)) if module_type == "Module" => Some(dir),
        _ => None,
    };
    let owner = if let Some(dir) = form {
        module_type = "FormModule";
        form_owner(repo, harvest, extra, dir)?
    } else {
        let command = if module_type == "CommandModule" {
            command_owner(repo, harvest, extra, path)
        } else {
            None
        };
        match command {
            Some(owner) => owner,
            None => object_owner(repo, harvest, extra, path)?,
        }
    };
    let object_id = owner.uuid?;
    if object_id.is_empty() {
        return None;
    }
    let object_name = nfc(owner.name.as_str());
    Some(MetadataModule {
        full_name: format!("{object_name}.{module_type}"),
        object_name,
        module_type: module_type.to_string(),
        property_id: property_id_by_type(module_type)?.to_string(),
        config_version: versions.get(object_id.as_str()).cloned(),
        object_id,
        code_path: Some(path.to_string()),
        extension_name: Some(extension_name(area)),
    })
}

/// Модули выгрузки Конфигуратора, область за областью. `versions` — карты
/// UUID → версия по описям областей в том же порядке.
pub fn configurator_rows(
    repo: &Repo,
    scan: &RepoScan,
    harvest: &Harvest,
    versions: &[BTreeMap<String, String>],
) -> Vec<MetadataModule> {
    let mut by_area: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for path in &scan.bsl_files {
        if let Some(area) = scan.sub_root_of(path.as_str()) {
            by_area.entry(area).or_default().push(path.as_str());
        }
    }
    let empty: BTreeMap<String, String> = BTreeMap::new();
    let mut extra = Extra::default();
    let mut rows: Vec<MetadataModule> = Vec::new();
    for at in 0..scan.sub_roots.len() {
        let area = scan.sub_roots[at].as_str();
        let versions = versions.get(at).unwrap_or(&empty);
        if let Some(files) = by_area.get(area) {
            for path in files {
                let row = configurator_row(repo, harvest, &mut extra, versions, area, path);
                if let Some(row) = row {
                    rows.push(row);
                }
            }
        }
    }
    rows
}

/// Описания проектов EDT, уже прочитанные ради модулей.
#[derive(Default)]
struct EdtCache {
    /// Путь `.mdo` → идентификаторы; `None` — файл не читается.
    objects: BTreeMap<String, Option<MdoUuids>>,
    /// Папка `src` → проект расширения.
    extensions: BTreeMap<String, bool>,
}

fn edt_uuid(
    repo: &Repo,
    cache: &mut EdtCache,
    mdo: &str,
    is_form: bool,
    child: Option<&str>,
) -> Option<String> {
    if !cache.objects.contains_key(mdo) {
        let found = match repo.read(mdo) {
            Ok(xml) => Some(uuids::mdo_uuids(xml.as_str())),
            Err(_) => None,
        };
        cache.objects.insert(mdo.to_string(), found);
    }
    let found = match cache.objects.get(mdo) {
        Some(Some(found)) => found,
        _ => return None,
    };
    match child {
        Some(name) if is_form => found.forms.get(name).cloned(),
        Some(name) => found.commands.get(name).cloned(),
        None => found.root.clone(),
    }
}

fn edt_row(repo: &Repo, cache: &mut EdtCache, path: &str) -> Option<MetadataModule> {
    let mut module_type = module_type_by_filename(paths::file_name(path)?)?;
    let dir = paths::parent(path)?;
    let container = paths::parent(dir)?;
    // Папка формы и команды лежит на два уровня глубже папки объекта.
    let is_form = module_type == "Module" && paths::file_name(container)? == "Forms";
    let is_command = module_type == "CommandModule" && paths::file_name(container)? == "Commands";
    let mut child: Option<&str> = None;
    let mut object_dir = dir;
    if is_form || is_command {
        child = Some(paths::file_name(dir)?);
        object_dir = paths::parent(container)?;
    }
    let owner = paths::file_name(object_dir)?;
    let folder = paths::parent_name(object_dir)?;
    if folder == "src" || owner == "Configuration" {
        return None;
    }
    if is_form || (module_type == "Module" && folder == "CommonForms") {
        module_type = "FormModule";
    }
    let mdo = paths::join(object_dir, format!("{owner}.mdo").as_str());
    let object_id = edt_uuid(repo, cache, mdo.as_str(), is_form, child)?;
    let object_name = match child {
        Some(name) => {
            let kind = if is_form { "Form" } else { "Command" };
            nfc(format!("{folder}.{owner}.{kind}.{name}").as_str())
        }
        None => nfc(format!("{folder}.{owner}").as_str()),
    };
    let src = paths::parent(paths::parent(object_dir)?)?;
    if !cache.extensions.contains_key(src) {
        let extension = edt::src_is_extension(repo, src) || in_extension_dir(src);
        cache.extensions.insert(src.to_string(), extension);
    }
    let extension = match cache.extensions.get(src) {
        Some(true) => src.to_string(),
        _ => String::new(),
    };
    Some(MetadataModule {
        full_name: format!("{object_name}.{module_type}"),
        object_name,
        module_type: module_type.to_string(),
        object_id,
        property_id: property_id_by_type(module_type)?.to_string(),
        // Описи выгрузки в EDT нет, версия неизвестна.
        config_version: None,
        code_path: Some(path.to_string()),
        extension_name: Some(extension),
    })
}

/// Модули проектов EDT, основа первой.
pub fn edt_rows(repo: &Repo, srcs: &[String]) -> Vec<MetadataModule> {
    let mut cache = EdtCache::default();
    let mut rows: Vec<MetadataModule> = Vec::new();
    for src in srcs {
        for path in repo.walk(src.as_str(), false) {
            if paths::extension(path.as_str()) != Some("bsl") {
                continue;
            }
            if let Some(row) = edt_row(repo, &mut cache, path.as_str()) {
                rows.push(row);
            }
        }
    }
    rows
}
