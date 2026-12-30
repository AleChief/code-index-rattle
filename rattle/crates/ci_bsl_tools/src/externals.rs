//! Внешние отчёты и обработки: прежние имена и тёзки.
//!
//! До 1.28.0 формы и схемы внешних файлов хранились под именами объектов конфигурации
//! (`Report.X`), поэтому такое имя, если в конфигурации его нет, находит внешний объект.
//! Когда внешних с одним именем несколько, у каждой в имени папка: `ExternalReport.X (Папка)`.

use crate::common::{resolve_object, resolve_object_name};
use crate::json::{count, set, text};
use crate::names::{by_bytes, canonical_meta_type, name_key};
use ci_bsl_store::Tables;
use ci_json::Json;
use std::cmp::Ordering;

const TEMPLATE: &str = ".Template.";
/// Сколько тёзок назвать в ответе.
const NAMESAKES_SHOWN: usize = 10;

/// То же имя среди внешних отчётов и обработок. `None` — вид другой.
fn external_name(name: &str) -> Option<String> {
    let (kind, rest) = name.split_once('.')?;
    match canonical_meta_type(kind)? {
        "Report" | "ExternalReport" => Some(format!("ExternalReport.{rest}")),
        "DataProcessor" | "ExternalDataProcessor" => Some(format!("ExternalDataProcessor.{rest}")),
        _ => None,
    }
}

/// Имя владельца без макета и хвост с макетом.
fn split_template(name: &str) -> (&str, &str) {
    match name.find(TEMPLATE) {
        Some(at) => name.split_at(at),
        None => (name, ""),
    }
}

/// Сколько у внешнего объекта форм и исходящих связей.
fn weight(data: &Tables, kind: &str, full_name: &str) -> (usize, usize) {
    let owner = format!("{kind}s{}", &full_name[kind.len()..]);
    let mut forms = 0;
    for form in data.forms() {
        if form.owner_full_name == owner {
            forms += 1;
        }
    }
    let mut links = 0;
    for link in data.data_links() {
        if link.from_object == full_name {
            links += 1;
        }
    }
    (forms, links)
}

/// Внешние отчёты и обработки, которые делят это имя. Самая полная (по числу форм и связей)
/// идёт первой. Пусто, если имя указывает на один объект.
pub fn external_namesakes(data: &Tables, name: &str) -> Vec<String> {
    let external = match external_name(name) {
        Some(external) => external,
        None => return Vec::new(),
    };
    if resolve_object(data, name).1 {
        return Vec::new();
    }
    let (owner, _) = split_template(external.as_str());
    let kind = owner.split('.').next().unwrap_or("");
    let start = format!("{} (", name_key(owner));
    let mut found = Vec::new();
    for row in data.objects() {
        if row.meta_type == kind
            && ci_bsl_base::key(row.full_name.as_str()).starts_with(start.as_str())
        {
            let (forms, links) = weight(data, kind, row.full_name.as_str());
            found.push((forms, links, row.full_name.clone()));
        }
    }
    found.sort_by(|a, b| match (b.0, b.1).cmp(&(a.0, a.1)) {
        Ordering::Equal => by_bytes(a.2.as_str(), b.2.as_str()),
        other => other,
    });
    let mut out = Vec::with_capacity(found.len());
    for (_, _, name) in found {
        out.push(name);
    }
    out
}

/// `resolve_object`, который находит внешний объект и по прежнему имени. Из тёзок берётся
/// самая полная, остальные называет `note_namesakes`. В поиске ссылок не нужен: код
/// обращается к объекту конфигурации, и такие ссылки хранятся под её именем.
pub fn resolve_object_or_external(data: &Tables, input: &str) -> (String, bool) {
    let (name, found) = resolve_object(data, input);
    if found {
        return (name, true);
    }
    if let Some(external) = external_name(name.as_str()) {
        if let Some(external) = resolve_object_name(data, external.as_str()) {
            return (external, true);
        }
    }
    let (_, tail) = split_template(name.as_str());
    for owner in external_namesakes(data, name.as_str()) {
        if let Some(external) = resolve_object_name(data, format!("{owner}{tail}").as_str()) {
            return (external, true);
        }
    }
    (name, false)
}

/// Имя для запроса, где нужна строка, а не признак «есть ли объект».
pub fn canonical_object_name(data: &Tables, input: &str) -> String {
    resolve_object_or_external(data, input).0
}

/// Сказать в ответе, что имя носят несколько внешних обработок, и назвать точные имена.
pub fn note_namesakes(result: &mut Json, namesakes: &[String]) {
    if namesakes.is_empty() {
        return;
    }
    let mut shown = Vec::new();
    for name in namesakes.iter().take(NAMESAKES_SHOWN) {
        shown.push(text(name.as_str()));
    }
    set(result, "namesakes_total", count(namesakes.len()));
    set(result, "namesakes", Json::Array(shown));
    let hint = "Это имя носят несколько внешних обработок или отчётов. Первой отвечает самая \
                полная. Только одна из них — тот же вызов с точным именем из namesakes.";
    set(result, "namesakes_hint", text(hint));
}

/// Внешняя обработка или отчёт, чья форма описана в файле `path`.
pub fn external_form_owner(data: &Tables, form_name: &str, path: &str) -> Option<String> {
    for form in data.forms() {
        let owner = form.owner_full_name.as_str();
        let is_external =
            owner.starts_with("ExternalDataProcessors.") || owner.starts_with("ExternalReports.");
        if is_external
            && form.form_name == form_name
            && crate::json::parse_texts(form.source_paths_json.as_str())
                .iter()
                .any(|own: &String| own == path)
        {
            return Some(owner.to_string());
        }
    }
    None
}

/// Прежнее имя внешнего объекта в тексте SQL или в ключе графа.
#[derive(Debug, Clone, PartialEq)]
pub enum FormerRef {
    /// То же значение с нынешним видом.
    One(String),
    /// Имя у нескольких: начало до папки, конец после неё и сами значения.
    Several {
        head: String,
        tail: String,
        names: Vec<String>,
    },
}

fn with_form_prefix(found: FormerRef) -> FormerRef {
    match found {
        FormerRef::One(name) => FormerRef::One(format!("form::{name}")),
        FormerRef::Several { head, tail, names } => {
            let mut keys = Vec::with_capacity(names.len());
            for name in names {
                keys.push(format!("form::{name}"));
            }
            FormerRef::Several {
                head: format!("form::{head}"),
                tail,
                names: keys,
            }
        }
    }
}

/// Ключ формы без файла в конце: раньше формы разных копий различал файл, теперь — имя
/// обработки.
fn former_form_ref(data: &Tables, body: &str) -> Option<FormerRef> {
    let (key, path) = match body.split_once("::source=") {
        Some(parts) => parts,
        None => return Some(with_form_prefix(former_name_ref(data, body)?)),
    };
    if let Some((_, event)) = key.split_once("::") {
        let form = event.split("::").next().unwrap_or("");
        if let Some(owner) = external_form_owner(data, form, path) {
            return Some(FormerRef::One(format!("form::{owner}::{event}")));
        }
    }
    let any = if path.ends_with('%') { "%" } else { "" };
    let found = former_name_ref(data, format!("{key}{any}").as_str())?;
    Some(with_form_prefix(found))
}

fn former_name_ref(data: &Tables, value: &str) -> Option<FormerRef> {
    let (folder, rest) = value.split_once('.')?;
    let kind = match folder {
        "Report" | "Reports" => "Report",
        "DataProcessor" | "DataProcessors" => "DataProcessor",
        _ => return None,
    };
    let is_end = |ch: char| ch == '.' || ch == '%' || ch == '*' || ch == ':';
    let name = rest.split(is_end).next().unwrap_or("");
    if name.is_empty() {
        return None;
    }
    let plain = format!("{kind}.{name}");
    if resolve_object_name(data, plain.as_str()).is_some() {
        return None;
    }
    if resolve_object_name(data, format!("External{plain}").as_str()).is_some() {
        return Some(FormerRef::One(format!("External{value}")));
    }
    let owners = external_namesakes(data, plain.as_str());
    if owners.is_empty() {
        return None;
    }
    let tail = &rest[name.len()..];
    let mut names = Vec::with_capacity(owners.len());
    for owner in owners {
        if let Some((_, own)) = owner.split_once('.') {
            names.push(format!("External{folder}.{own}{tail}"));
        }
    }
    Some(FormerRef::Several {
        head: format!("External{folder}.{name}"),
        tail: tail.to_string(),
        names,
    })
}

/// Разобрать значение из SQL: `Report.X`, `Reports.X`, имя макета, шаблон `LIKE` или ключ
/// графа вызовов (`form::Reports.X::Форма::Событие`). `None` — замена не нужна.
pub fn former_external_ref(data: &Tables, value: &str) -> Option<FormerRef> {
    match value.strip_prefix("form::") {
        Some(body) => former_form_ref(data, body),
        None => former_name_ref(data, value),
    }
}
