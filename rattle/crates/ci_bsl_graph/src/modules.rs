//! Модули конфигурации: вид по пути, экспортные процедуры, пара «расширение — основа».

use crate::meta_tables::ALL_OBJECT_FOLDERS;
use crate::names::nfc;
use ci_base::rows::Function;
use ci_bsl_base::MetadataModule;
use std::collections::HashMap;

/// Процедура экспортная, если после списка параметров стоит `Экспорт`. Признак
/// оригинала; английское `Export` он не узнаёт.
const EXPORT_MARK: &str = ") Экспорт";

pub fn is_exported(function: &Function) -> bool {
    match &function.args {
        Some(args) => args.contains(EXPORT_MARK),
        None => false,
    }
}

/// Имя общего модуля по хвосту пути, в обеих раскладках. Папки на macOS бывают в разложенной
/// форме Юникода, а в коде имя собранное, поэтому оно приводится к NFC.
pub fn common_module_name(path: &str) -> Option<String> {
    let dir = path.strip_suffix("/Module.bsl")?;
    let (head, name) = dir.rsplit_once('/')?;
    if name == "Ext" {
        if let Some((folder, object)) = head.rsplit_once('/') {
            if last_segment(folder).eq_ignore_ascii_case("CommonModules") {
                return Some(nfc(object));
            }
        }
    }
    if last_segment(head).eq_ignore_ascii_case("CommonModules") {
        Some(nfc(name))
    } else {
        None
    }
}

pub fn last_segment(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some((_, name)) => name,
        None => path,
    }
}

/// Вид модуля для адресации вызова.
pub struct ModuleKind {
    /// `common` — вызов `Модуль.Метод`, `manager` — `Справочники.Объект.Метод`, `other`.
    pub kind: &'static str,
    pub owner: Option<String>,
    pub folder: Option<String>,
}

fn is_folder(name: &str) -> bool {
    for (folder, _) in ALL_OBJECT_FOLDERS {
        if folder.eq_ignore_ascii_case(name) {
            return true;
        }
    }
    false
}

/// Папка вида и имя объекта по пути каталога объекта.
fn object_of(dir: &str) -> Option<(&str, &str)> {
    let (head, object) = dir.rsplit_once('/')?;
    let folder = last_segment(head);
    if is_folder(folder) {
        Some((folder, object))
    } else {
        None
    }
}

pub fn classify_module(path: &str) -> ModuleKind {
    if let Some(name) = common_module_name(path) {
        return ModuleKind {
            kind: "common",
            owner: Some(name),
            folder: None,
        };
    }
    if let Some(dir) = path.strip_suffix("/ManagerModule.bsl") {
        let mut found = None;
        if let Some(object_dir) = dir.strip_suffix("/Ext") {
            found = object_of(object_dir);
        }
        if found.is_none() {
            found = object_of(dir);
        }
        if let Some((folder, object)) = found {
            return ModuleKind {
                kind: "manager",
                owner: Some(nfc(object)),
                folder: Some(folder.to_string()),
            };
        }
    }
    ModuleKind {
        kind: "other",
        owner: None,
        folder: None,
    }
}

/// Область — расширение, судя по пути. `sub_config` основы пуст или `src/cf`.
fn is_extension_area(area: &str) -> bool {
    for part in area.split('/') {
        if part.eq_ignore_ascii_case("extensions") || part.eq_ignore_ascii_case("cfe") {
            return true;
        }
    }
    false
}

fn area_of(module: &MetadataModule) -> &str {
    match &module.extension_name {
        Some(name) => name.as_str(),
        None => "",
    }
}

/// Поиск модулей метаданных по имени и по пути.
pub struct ModuleMap {
    by_name: HashMap<String, Vec<usize>>,
    by_path: HashMap<String, Vec<usize>>,
}

fn add(map: &mut HashMap<String, Vec<usize>>, key: &str, value: usize) {
    match map.get_mut(key) {
        Some(list) => list.push(value),
        None => {
            map.insert(key.to_string(), vec![value]);
        }
    }
}

impl ModuleMap {
    pub fn new(modules: &[MetadataModule]) -> ModuleMap {
        let mut map = ModuleMap {
            by_name: HashMap::new(),
            by_path: HashMap::new(),
        };
        let mut i = 0;
        for module in modules {
            add(&mut map.by_name, module.full_name.as_str(), i);
            if let Some(path) = &module.code_path {
                add(&mut map.by_path, path.as_str(), i);
            }
            i += 1;
        }
        map
    }

    /// Единственный модуль с этим именем вне расширений. Имя области пусто только у
    /// корня и `base/`; если пустых нет, основа — единственная не-расширение.
    fn base_of(&self, modules: &[MetadataModule], full_name: &str) -> Option<usize> {
        let all = self.by_name.get(full_name)?;
        if all.len() == 1 {
            return Some(all[0]);
        }
        let mut roots = Vec::new();
        let mut others = Vec::new();
        for i in all {
            let area = area_of(&modules[*i]);
            if area.is_empty() {
                roots.push(*i);
            } else if !is_extension_area(area) {
                others.push(*i);
            }
        }
        let areas = if roots.is_empty() { others } else { roots };
        if areas.len() == 1 {
            Some(areas[0])
        } else {
            None
        }
    }

    /// Путь того же модуля в основной конфигурации. `None` — `path` не из
    /// расширения или основа не определяется однозначно.
    pub fn base_module_path(&self, modules: &[MetadataModule], path: &str) -> Option<String> {
        for i in self.by_path.get(path)? {
            if area_of(&modules[*i]).is_empty() {
                continue;
            }
            if let Some(base) = self.base_of(modules, modules[*i].full_name.as_str()) {
                if let Some(code_path) = &modules[base].code_path {
                    if code_path != path {
                        return Some(code_path.clone());
                    }
                }
            }
        }
        None
    }
}
