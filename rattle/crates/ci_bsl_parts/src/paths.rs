//! Пути выгрузки как строки с разделителем `/`. Повторяет нужную часть
//! `std::path::Path` и общие функции путей `index_extras/common.rs`.

use crate::nfc::nfc;
use std::cmp::Ordering;

/// Папки выгрузки и вид объекта в них, порядок оригинала.
pub const OBJECT_FOLDERS: [(&str, &str); 45] = [
    ("Subsystems", "Subsystem"),
    ("Catalogs", "Catalog"),
    ("Documents", "Document"),
    ("Enums", "Enum"),
    ("Constants", "Constant"),
    ("InformationRegisters", "InformationRegister"),
    ("AccumulationRegisters", "AccumulationRegister"),
    ("AccountingRegisters", "AccountingRegister"),
    ("CalculationRegisters", "CalculationRegister"),
    ("DataProcessors", "DataProcessor"),
    ("Reports", "Report"),
    ("CommonModules", "CommonModule"),
    ("ChartsOfCharacteristicTypes", "ChartOfCharacteristicTypes"),
    ("ChartsOfAccounts", "ChartOfAccounts"),
    ("ChartsOfCalculationTypes", "ChartOfCalculationTypes"),
    ("ExchangePlans", "ExchangePlan"),
    ("BusinessProcesses", "BusinessProcess"),
    ("Tasks", "Task"),
    ("DocumentJournals", "DocumentJournal"),
    ("FilterCriteria", "FilterCriterion"),
    ("EventSubscriptions", "EventSubscription"),
    ("ScheduledJobs", "ScheduledJob"),
    ("FunctionalOptions", "FunctionalOption"),
    ("FunctionalOptionsParameters", "FunctionalOptionsParameter"),
    ("DefinedTypes", "DefinedType"),
    ("CommonAttributes", "CommonAttribute"),
    ("DocumentNumerators", "DocumentNumerator"),
    ("StyleItems", "StyleItem"),
    ("SettingsStorages", "SettingsStorage"),
    ("WSReferences", "WSReference"),
    ("WebServices", "WebService"),
    ("HTTPServices", "HTTPService"),
    ("Styles", "Style"),
    ("Languages", "Language"),
    ("SessionParameters", "SessionParameter"),
    ("Roles", "Role"),
    ("CommonForms", "CommonForm"),
    ("CommonCommands", "CommonCommand"),
    ("CommandGroups", "CommandGroup"),
    ("CommonTemplates", "CommonTemplate"),
    ("CommonPictures", "CommonPicture"),
    ("XDTOPackages", "XDTOPackage"),
    ("Sequences", "Sequence"),
    ("Bots", "Bot"),
    ("ExternalDataSources", "ExternalDataSource"),
];

/// Вид объекта по имени папки выгрузки.
pub fn meta_type_of(folder: &str) -> Option<&'static str> {
    for (name, meta_type) in OBJECT_FOLDERS {
        if name == folder {
            return Some(meta_type);
        }
    }
    None
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// Папка, в которой лежит путь. У корня файловой системы её нет.
pub fn parent(path: &str) -> Option<&str> {
    if path.is_empty() || path == "/" {
        return None;
    }
    match path.rfind('/') {
        Some(0) => Some("/"),
        Some(at) => Some(&path[..at]),
        None => Some(""),
    }
}

/// Последний сегмент пути.
pub fn file_name(path: &str) -> &str {
    match path.rfind('/') {
        Some(at) => &path[at + 1..],
        None => path,
    }
}

/// Имя папки, в которой лежит путь, или пустая строка.
pub fn parent_name(path: &str) -> &str {
    match parent(path) {
        Some(dir) => file_name(dir),
        None => "",
    }
}

/// Место точки, отделяющей расширение. У `.gitignore` расширения нет.
fn dot_of(name: &str) -> Option<usize> {
    match name.rfind('.') {
        Some(0) => None,
        found => found,
    }
}

/// Имя файла без расширения.
pub fn stem(path: &str) -> &str {
    let name = file_name(path);
    match dot_of(name) {
        Some(at) => &name[..at],
        None => name,
    }
}

pub fn extension(path: &str) -> Option<&str> {
    let name = file_name(path);
    match dot_of(name) {
        Some(at) => Some(&name[at + 1..]),
        None => None,
    }
}

/// Остаток пути после папки `dir`: пустой, если пути равны, `None` — путь не под ней.
pub fn strip_dir<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    if dir.is_empty() {
        return Some(path);
    }
    let rest = path.strip_prefix(dir)?;
    if rest.is_empty() || dir.ends_with('/') {
        return Some(rest);
    }
    rest.strip_prefix('/')
}

pub fn is_under(path: &str, dir: &str) -> bool {
    strip_dir(path, dir).is_some()
}

/// Путь от корня репозитория, как его хранят таблицы.
pub fn relative(root: &str, path: &str) -> String {
    strip_dir(path, root).unwrap_or(path).replace('\\', "/")
}

/// Сколько сегментов в относительном пути.
pub fn depth(path: &str) -> usize {
    let mut count = 0usize;
    for part in path.split('/') {
        if !part.is_empty() {
            count += 1;
        }
    }
    count
}

/// Порядок путей по сегментам: `a/b` раньше `a-b`, как у `Path`.
pub fn compare(left: &str, right: &str) -> Ordering {
    let mut a = left.split('/');
    let mut b = right.split('/');
    loop {
        match (a.next(), b.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let order = x.as_bytes().cmp(y.as_bytes());
                if order != Ordering::Equal {
                    return order;
                }
            }
        }
    }
}

/// Полное имя подсистемы по пути описания внутри папки `Subsystems`:
/// `Subsystem.<Имя>.Subsystem.<Вложенная>`. Раскладки: `A/Subsystems/B.xml`
/// у Конфигуратора и `A/Subsystems/B/B.mdo` у EDT; иная — `None`.
pub fn subsystem_full_name(subsystems_dir: &str, descriptor: &str) -> Option<String> {
    let rest = strip_dir(descriptor, subsystems_dir)?;
    let mut parts: Vec<&str> = Vec::new();
    for part in rest.split('/') {
        parts.push(part);
    }
    let file = parts.pop()?;
    let own = stem(file);
    match extension(file) {
        Some("xml") => parts.push(own),
        Some("mdo") => {
            // EDT: описание лежит в папке своего имени.
            if parts.last().copied() != Some(own) {
                return None;
            }
        }
        _ => return None,
    }
    if parts.len() % 2 == 0 {
        return None;
    }
    // Чётные места — имена, нечётные — папки `Subsystems` между ними.
    let mut full = String::new();
    let mut at = 0usize;
    for part in parts {
        if at % 2 == 1 {
            if part != "Subsystems" {
                return None;
            }
        } else {
            if part.is_empty() {
                return None;
            }
            if at > 0 {
                full.push('.');
            }
            full.push_str("Subsystem.");
            full.push_str(nfc(part).as_str());
        }
        at += 1;
    }
    Some(full)
}

/// Владелец и имя по папке самой формы: `Catalogs/Товары/Forms/Элемент` →
/// `Catalogs.Товары` и `Элемент`, `CommonForms/Вход` → `CommonForms.Вход` и `Вход`.
pub fn form_owner(dir: &str) -> Option<(String, String)> {
    let name = file_name(dir);
    if name.is_empty() {
        return None;
    }
    let container = parent(dir)?;
    match file_name(container) {
        "CommonForms" => Some((format!("CommonForms.{name}"), name.to_string())),
        "Forms" => {
            let object = parent(container)?;
            let folder = parent_name(object);
            let owner = file_name(object);
            if folder.is_empty() || owner.is_empty() {
                return None;
            }
            Some((format!("{folder}.{owner}"), name.to_string()))
        }
        _ => None,
    }
}

/// Владелец макета объекта по пути описания:
/// `Catalogs/Контрагенты/Templates/X.xml` → `Catalog.Контрагенты`.
pub fn template_owner(path: &str) -> Option<String> {
    let object = parent(parent(path)?)?;
    let meta_type = meta_type_of(parent_name(object))?;
    Some(format!("{}.{}", meta_type, nfc(file_name(object))))
}
