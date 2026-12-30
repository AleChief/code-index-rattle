//! Пути модулей форм в раскладках Конфигуратора и 1C:EDT.

use crate::meta_tables::ALL_OBJECT_FOLDERS;
use ci_base::form_bin::is_form_bin;
use ci_base::index::Index;

/// Сегмент пути, `back`-й с конца (1 — последний); пусто, если его нет.
fn from_end<'a>(parts: &[&'a str], back: usize) -> &'a str {
    if back <= parts.len() {
        parts[parts.len() - back]
    } else {
        ""
    }
}

fn is_object_folder(name: &str) -> bool {
    for (folder, _) in ALL_OBJECT_FOLDERS {
        if *folder == name {
            return true;
        }
    }
    false
}

/// Объекты, чей модуль тоже называется `Module.bsl`.
fn has_plain_module(folder: &str) -> bool {
    match folder {
        "CommonModules" | "HTTPServices" | "WebServices" | "IntegrationServices" | "Bots" => true,
        _ => false,
    }
}

/// Папка формы: сколько первых сегментов пути модуля её составляют и раскладка ли
/// это 1C:EDT. Разбор идёт с конца: `Forms` называют и объекты, и папки над выгрузкой.
pub fn form_dir(parts: &[&str]) -> Option<(usize, bool)> {
    if from_end(parts, 1) == "Form.bin" && from_end(parts, 2) == "Ext" {
        return form_at(parts, parts.len() - 2, false);
    }
    if from_end(parts, 1) != "Module.bsl" {
        return None;
    }
    let count = parts.len();
    if from_end(parts, 2) == "Form" && from_end(parts, 3) == "Ext" {
        return form_at(parts, count - 3, false);
    }
    let folder = from_end(parts, 4);
    let forms = from_end(parts, 3);
    if from_end(parts, 2) == "Ext"
        && (forms == "Forms" || forms == "CommonForms")
        && has_plain_module(folder)
    {
        // Форма EDT с именем `Ext` у объекта, названного как вид, либо модуль
        // Конфигуратора у объекта с именем `Forms`.
        let kind = from_end(parts, 5);
        let nested = kind == "Tables" || kind == "Cubes" || kind == "DimensionTables";
        let edt_object = is_object_folder(kind) && from_end(parts, 6) == "src";
        let service = folder == "IntegrationServices" || folder == "Bots";
        if forms != "Forms" || !(edt_object || (service && (nested || is_object_folder(kind)))) {
            return None;
        }
    }
    form_at(parts, count - 1, true)
}

/// Папка из `count` сегментов — папка формы, если перед именем стоит `Forms`.
fn form_at(parts: &[&str], count: usize, edt: bool) -> Option<(usize, bool)> {
    if count < 2 {
        return None;
    }
    match parts[count - 2] {
        "Forms" | "CommonForms" => Some((count, edt)),
        _ => None,
    }
}

/// Модуль формы объекта или общей формы.
pub fn is_form_module_path(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    form_dir(&parts).is_some()
}

/// Модуль обычной формы, распакованный рядом с её `Form.bin`; `None` — `path` не `Form.bin`.
pub fn unpacked_module(path: &str) -> Option<String> {
    let dir = path.strip_suffix("/Form.bin")?;
    Some(format!("{dir}/Form/Module.bsl"))
}

/// Модуль обычной формы: сам `Form.bin` или распакованный из него `Form/Module.bsl`.
pub fn is_ordinary_form_module(index: &Index, path: &str) -> bool {
    if is_form_bin(path) {
        return true;
    }
    match path.strip_suffix("/Ext/Form/Module.bsl") {
        Some(dir) => index.find(format!("{dir}/Ext/Form.bin").as_str()).is_some(),
        None => false,
    }
}

/// Где может лежать модуль объекта, которому принадлежит форма; пусто — `path`
/// не модуль формы объекта. У внешней обработки в исходниках `.obj.bsl` мест два.
pub fn form_owner_object_module_candidates(path: &str) -> Vec<String> {
    let parts: Vec<&str> = path.split('/').collect();
    let mut out = Vec::new();
    if let Some((count, edt)) = form_dir(&parts) {
        if count > 2 && parts[count - 2] == "Forms" && !parts[count - 1].is_empty() {
            let dir = parts[..count - 2].join("/");
            out.push(if edt {
                format!("{dir}/ObjectModule.bsl")
            } else {
                format!("{dir}/Ext/ObjectModule.bsl")
            });
        }
    } else if from_end(&parts, 1) == "Form.obj.bsl"
        && from_end(&parts, 3) == "Form"
        && !from_end(&parts, 2).is_empty()
        && parts.len() > 3
    {
        let dir = parts[..parts.len() - 3].join("/");
        out.push(format!("{dir}/ExternalDataProcessor.obj.bsl"));
        out.push(format!("{dir}/ExternalReport.obj.bsl"));
    }
    out
}
