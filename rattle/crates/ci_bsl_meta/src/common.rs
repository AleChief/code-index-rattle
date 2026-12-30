//! Общее для разборов выгрузки 1С: папки и виды объектов, полные имена по
//! путям, корни областей. Нужно и `ci_bsl_parts`, и `ci_bsl_graph`.
//!
//! Все пути — от корня репозитория, разделитель `/`, сам корень — пустая строка.

use crate::externals::is_unpacked_area;
use crate::files::Repo;
use crate::{dump_info, header, paths};
use ci_bsl_base::nfc::nfc;
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// Папки, объектам которых разбирают состав: реквизиты, измерения или
/// собственный тип значения.
pub const OBJECT_FOLDERS: [(&str, &str); 21] = [
    ("Catalogs", "Catalog"),
    ("Documents", "Document"),
    ("DataProcessors", "DataProcessor"),
    ("Reports", "Report"),
    ("InformationRegisters", "InformationRegister"),
    ("AccumulationRegisters", "AccumulationRegister"),
    ("AccountingRegisters", "AccountingRegister"),
    ("CalculationRegisters", "CalculationRegister"),
    ("ChartsOfCharacteristicTypes", "ChartOfCharacteristicTypes"),
    ("ChartsOfAccounts", "ChartOfAccounts"),
    ("ChartsOfCalculationTypes", "ChartOfCalculationTypes"),
    ("ExchangePlans", "ExchangePlan"),
    ("BusinessProcesses", "BusinessProcess"),
    ("Tasks", "Task"),
    ("Enums", "Enum"),
    ("Constants", "Constant"),
    ("DefinedTypes", "DefinedType"),
    ("SessionParameters", "SessionParameter"),
    ("CommonAttributes", "CommonAttribute"),
    ("FilterCriteria", "FilterCriterion"),
    ("ScheduledJobs", "ScheduledJob"),
];

/// Папки всех видов верхнего уровня: `<область>/<Папка>/<Имя>.xml`.
pub const ALL_OBJECT_FOLDERS: [(&str, &str); 45] = [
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

/// Вид объекта по папке из [`OBJECT_FOLDERS`].
pub fn structured_type(folder: &str) -> Option<&'static str> {
    for (name, meta_type) in OBJECT_FOLDERS {
        if name == folder {
            return Some(meta_type);
        }
    }
    None
}

/// Вид объекта по папке выгрузки: `CommonModules` → `CommonModule`.
pub fn meta_type_of(folder: &str) -> Option<&'static str> {
    for (name, meta_type) in ALL_OBJECT_FOLDERS {
        if name == folder {
            return Some(meta_type);
        }
    }
    None
}

/// То же для имени от пользователя: регистр латиницы не важен.
pub fn meta_type_by_folder(folder: &str) -> Option<&'static str> {
    for (name, meta_type) in ALL_OBJECT_FOLDERS {
        if name.eq_ignore_ascii_case(folder) {
            return Some(meta_type);
        }
    }
    None
}

/// Папка выгрузки по виду объекта: `Document` → `Documents`.
pub fn plural_folder(meta_type: &str) -> Option<&'static str> {
    for (folder, singular) in ALL_OBJECT_FOLDERS {
        if singular == meta_type {
            return Some(folder);
        }
    }
    None
}

/// Вид, который бывает в составе конфигурации. Набор тот же, что у папок.
pub fn is_known_type(meta_type: &str) -> bool {
    plural_folder(meta_type).is_some()
}

/// Папка с содержимым выгрузки рядом с `Configuration.xml`.
pub fn is_dump_folder(name: &str) -> bool {
    name == "Ext" || meta_type_of(name).is_some()
}

/// Вид и полное имя объекта по пути его XML: `Catalogs/X.xml` → `Catalog.X`.
/// Только папки из [`OBJECT_FOLDERS`].
pub fn object_full_name_from_path(path: &str) -> Option<(&'static str, String)> {
    if paths::extension(path)? != "xml" {
        return None;
    }
    let meta_type = structured_type(paths::parent_name(path)?)?;
    let name = nfc(paths::stem(path)?);
    Some((meta_type, format!("{meta_type}.{name}")))
}

/// То же для всех видов верхнего уровня.
pub fn object_full_name_any(path: &str) -> Option<(&'static str, String)> {
    if paths::extension(path)? != "xml" {
        return None;
    }
    let meta_type = meta_type_of(paths::parent_name(path)?)?;
    let name = nfc(paths::stem(path)?);
    Some((meta_type, format!("{meta_type}.{name}")))
}

/// Полное имя подсистемы по пути описания внутри папки `Subsystems`:
/// `Subsystem.<Имя>.Subsystem.<Вложенная>`. Раскладки: `A/Subsystems/B.xml`
/// у Конфигуратора и `A/Subsystems/B/B.mdo` у EDT; иная — `None`.
pub fn subsystem_full_name(subsystems_dir: &str, descriptor: &str) -> Option<String> {
    let rest = paths::inside(descriptor, subsystems_dir)?;
    let own = paths::stem(rest)?;
    let mut parts: Vec<&str> = Vec::new();
    if let Some(dir) = paths::parent(rest) {
        if !dir.is_empty() {
            for part in dir.split('/') {
                parts.push(part);
            }
        }
    }
    match paths::extension(rest) {
        Some("xml") => parts.push(own),
        // EDT: описание лежит в папке своего имени.
        Some("mdo") if parts.last().copied() == Some(own) => {}
        _ => return None,
    }
    // Чётные места — имена, нечётные — папки `Subsystems` между ними.
    if parts.len() % 2 == 0 {
        return None;
    }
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

/// Папка `Subsystems` ближайшей к файлу области из `roots`.
pub fn subsystems_dir_of(roots: &[String], path: &str) -> Option<String> {
    let mut best: Option<String> = None;
    for root in roots {
        let dir = paths::join(root.as_str(), "Subsystems");
        if paths::inside(path, dir.as_str()).is_none() {
            continue;
        }
        let deeper = match &best {
            Some(found) => paths::depth(dir.as_str()) >= paths::depth(found.as_str()),
            None => true,
        };
        if deeper {
            best = Some(dir);
        }
    }
    best
}

/// Лежит ли область в папке расширений: сегмент `extensions` или `cfe`.
pub fn in_extension_dir(area: &str) -> bool {
    for part in area.split('/') {
        if part.eq_ignore_ascii_case("extensions") || part.eq_ignore_ascii_case("cfe") {
            return true;
        }
    }
    false
}

/// Имя области в таблицах: путь от корня, а у корня и `base/` — пустая строка.
pub fn extension_name(area: &str) -> String {
    if area == "base" {
        String::new()
    } else {
        area.to_string()
    }
}

/// Сначала основа, затем остальные области, последними — расширения; внутри
/// групп — по пути. От порядка зависит, чья копия объекта останется.
pub fn compare_areas(left: &str, right: &str) -> Ordering {
    let a = (in_extension_dir(left), !extension_name(left).is_empty());
    let b = (in_extension_dir(right), !extension_name(right).is_empty());
    match a.cmp(&b) {
        Ordering::Equal => paths::compare(left, right),
        order => order,
    }
}

/// Корни областей выгрузки Конфигуратора: папки с `Configuration.xml` на любой
/// глубине, основа первой.
pub fn sub_config_roots(repo: &Repo) -> Vec<String> {
    let mut roots: Vec<String> = Vec::new();
    for path in repo.walk("", true) {
        if paths::file_name(path.as_str()) == Some("Configuration.xml") {
            if let Some(dir) = paths::parent(path.as_str()) {
                if !is_unpacked_area(repo, dir) {
                    roots.push(dir.to_string());
                }
            }
        }
    }
    roots.sort_by(|a: &String, b: &String| compare_areas(a.as_str(), b.as_str()));
    roots
}

/// Ближайшая к файлу область: папка с `Configuration.xml` среди его предков.
pub fn sub_root_for_path(repo: &Repo, path: &str) -> Option<String> {
    let mut current = paths::parent(path);
    while let Some(dir) = current {
        if repo.is_file(paths::join(dir, "Configuration.xml").as_str())
            && !is_unpacked_area(repo, dir)
        {
            return Some(dir.to_string());
        }
        current = paths::parent(dir);
    }
    None
}

/// Область — выгрузка расширения: лежит в `extensions`/`cfe` либо в начале её
/// `Configuration.xml` указано назначение расширения.
pub fn is_extension_area(repo: &Repo, area: &str) -> bool {
    const PURPOSE: &[u8] = b"<ConfigurationExtensionPurpose";
    if in_extension_dir(area) {
        return true;
    }
    // Назначение стоит до состава конфигурации; дальше оригинал не смотрит.
    let path = paths::join(area, "Configuration.xml");
    let head = repo.head(path.as_str(), 64 * 1024);
    let mut at = 0usize;
    while at + PURPOSE.len() <= head.len() {
        if head[at] == b'<' && head[at..].starts_with(PURPOSE) {
            return true;
        }
        at += 1;
    }
    false
}

/// Собственный ли это объект расширения, судя по его копии `content` в области
/// `area`. Конфигуратор помечает только заимствованные объекты.
pub fn is_own_extension_object(repo: &Repo, area: &str, content: &str) -> bool {
    if extension_name(area).is_empty() {
        return false;
    }
    match header::object_belonging(content) {
        Some(belonging) => belonging == "Native",
        None => is_extension_area(repo, area),
    }
}

/// Владелец объекта: пустая строка, если его копия есть в основе или
/// заимствована, иначе путь первого расширения, где он свой.
pub fn object_sub_config(repo: &Repo, roots: &[String], folder: &str, stem: &str) -> String {
    let mut owner = String::new();
    for root in roots {
        let wanted = paths::join(
            paths::join(root.as_str(), folder).as_str(),
            format!("{stem}.xml").as_str(),
        );
        let path = match repo.equivalent(wanted.as_str()) {
            Some(path) => path,
            None => continue,
        };
        if !repo.is_file(path.as_str()) {
            continue;
        }
        let content = match repo.read(path.as_str()) {
            Ok(content) => content,
            Err(_) => continue,
        };
        if !is_own_extension_object(repo, root.as_str(), content.as_str()) {
            return String::new();
        }
        if owner.is_empty() {
            owner = extension_name(root.as_str());
        }
    }
    owner
}

/// Идентификатор объекта → полное имя по описям всех областей. Заимствованный
/// объект в составе подсистемы расширения указан идентификатором, а живёт в
/// основе, поэтому карта общая. Испорченная опись области пропускается.
pub fn build_id_map(repo: &Repo, roots: &[String]) -> BTreeMap<String, String> {
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    for root in roots {
        if let Ok(rows) = dump_info::read_area(repo, root.as_str()) {
            for row in rows {
                if let (Some(id), Some(name)) = (row.id, row.name) {
                    if !id.contains('.') {
                        names.insert(id, name);
                    }
                }
            }
        }
    }
    names
}

/// Владелец и имя по папке самой формы: `Catalogs/Товары/Forms/Элемент` →
/// `Catalogs.Товары` и `Элемент`, `CommonForms/Вход` → `CommonForms.Вход` и `Вход`.
pub fn form_owner_from_dir(dir: &str) -> Option<(String, String)> {
    let name = paths::file_name(dir)?;
    let container = paths::parent(dir)?;
    match paths::file_name(container)? {
        "CommonForms" => Some((format!("CommonForms.{name}"), name.to_string())),
        "Forms" => {
            let object = paths::parent(container)?;
            let folder = paths::parent_name(object)?;
            let owner = paths::file_name(object)?;
            Some((format!("{folder}.{owner}"), name.to_string()))
        }
        _ => None,
    }
}

/// Владелец и имя формы по пути её `Form.xml` в любой из двух раскладок:
/// `<Форма>/Ext/Form.xml` и `<Форма>/Form.xml`.
pub fn decode_form_path(repo: &Repo, path: &str) -> Option<(String, String)> {
    let dir = paths::parent(path)?;
    let mut nested: Option<(String, String)> = None;
    if paths::file_name(dir)? == "Ext" {
        if let Some(form) = paths::parent(dir) {
            nested = form_owner_from_dir(form);
        }
    }
    let flat = form_owner_from_dir(dir);
    let (owner, name) = match (nested, flat) {
        (Some(nested), Some(flat)) => {
            // `Ext` может быть и именем формы: различает глубина от корня выгрузки.
            let root = sub_root_for_path(repo, path).unwrap_or_default();
            let within = paths::inside(path, root.as_str())?;
            let common = paths::parent_name(dir)? == "CommonForms";
            if paths::depth(within) == if common { 3 } else { 5 } {
                flat
            } else {
                nested
            }
        }
        (Some(nested), None) => nested,
        (None, flat) => flat?,
    };
    Some((nfc(owner.as_str()), nfc(name.as_str())))
}

/// Владелец макета объекта по пути описания:
/// `Catalogs/Контрагенты/Templates/X.xml` → `Catalog.Контрагенты`.
pub fn template_owner_from_path(path: &str) -> Option<String> {
    let object = paths::parent(paths::parent(path)?)?;
    let name = paths::file_name(object)?;
    let meta_type = meta_type_of(paths::parent_name(object)?)?;
    Some(format!("{}.{}", meta_type, nfc(name)))
}

/// Описание формы: `Forms/<Имя>/Ext/Form.xml`. Файл `Forms/Form.xml` рядом с
/// папкой формы по имени `Form` — это её метаданные.
pub fn is_form_content(path: &str) -> bool {
    if paths::file_name(path) != Some("Form.xml") {
        return false;
    }
    match paths::parent_name(path) {
        Some("Forms") | Some("CommonForms") => false,
        _ => true,
    }
}

/// Ссылка на объект метаданных в значении свойства: известный вид и непустые
/// имена через точку, без пробелов.
pub fn metadata_reference(value: &str) -> Option<&str> {
    let text = value.trim();
    if text.len() < 3 || text.starts_with('*') {
        return None;
    }
    for symbol in text.chars() {
        if symbol.is_whitespace() {
            return None;
        }
    }
    let at = text.find('.')?;
    if !is_known_type(&text[..at]) {
        return None;
    }
    for part in text[at + 1..].split('.') {
        if part.is_empty() {
            return None;
        }
    }
    Some(text)
}
