//! Поисковые слова процедур для `search_terms`: слова имени, имя и синоним
//! объекта-владельца, комментарий над процедурой.

use crate::meta_forms::contains;
use crate::names::nfc;
use crate::usages::text_beyond_limit;
use ci_base::form_bin::is_bsl_module;
use ci_base::index::Index;
pub use ci_bsl_base::ProcedureTerms;
use ci_bsl_base::{BslData, MetadataObject, Name};
use std::collections::{HashMap, HashSet};

/// Подпись записей, построенных без модели.
pub const MECH_SIGNATURE: &str = "mech:v1";

/// Папки объектов, у которых бывают модули, и вид объекта.
const MODULE_FOLDERS: &[(&str, &str)] = &[
    ("Catalogs", "Catalog"),
    ("Documents", "Document"),
    ("DataProcessors", "DataProcessor"),
    ("Reports", "Report"),
    ("CommonModules", "CommonModule"),
    ("Enums", "Enum"),
    ("Constants", "Constant"),
    ("InformationRegisters", "InformationRegister"),
    ("AccumulationRegisters", "AccumulationRegister"),
    ("AccountingRegisters", "AccountingRegister"),
    ("CalculationRegisters", "CalculationRegister"),
    ("ChartsOfAccounts", "ChartOfAccounts"),
    ("ChartsOfCharacteristicTypes", "ChartOfCharacteristicTypes"),
    ("ChartsOfCalculationTypes", "ChartOfCalculationTypes"),
    ("ExchangePlans", "ExchangePlan"),
    ("BusinessProcesses", "BusinessProcess"),
    ("Tasks", "Task"),
    ("CommonForms", "CommonForm"),
    ("CommonCommands", "CommonCommand"),
    ("WebServices", "WebService"),
    ("HTTPServices", "HTTPService"),
    ("DocumentJournals", "DocumentJournal"),
    ("Sequences", "Sequence"),
    ("SettingsStorages", "SettingsStorage"),
    ("ExternalDataSources", "ExternalDataSource"),
    ("FilterCriteria", "FilterCriterion"),
];

fn is_cyrillic(c: char) -> bool {
    (c >= 'а' && c <= 'я') || (c >= 'А' && c <= 'Я') || c == 'ё' || c == 'Ё'
}

/// Граница слова внутри идентификатора между `chars[at - 1]` и `chars[at]`.
fn is_boundary(chars: &[char], at: usize) -> bool {
    let before = chars[at - 1];
    let c = chars[at];
    if before.is_lowercase() && c.is_uppercase() {
        return true;
    }
    if before.is_alphabetic() != c.is_alphabetic() {
        return true;
    }
    if before.is_alphabetic() && is_cyrillic(before) != is_cyrillic(c) {
        return true;
    }
    // Конец сокращения: `XMLReader` → `xml reader`.
    before.is_uppercase()
        && c.is_uppercase()
        && match chars.get(at + 1) {
            Some(next) => next.is_lowercase(),
            None => false,
        }
}

/// Слова идентификатора в нижнем регистре: `УточнитьДанныеПоШтрихкоду` →
/// `уточнить`, `данные`, `по`, `штрихкоду`. `ё` заменяется на `е`: в именах 1С
/// пишут и так, и так.
pub fn split_identifier(text: &str) -> Vec<String> {
    let mut chars = Vec::new();
    for c in text.chars() {
        chars.push(c);
    }
    let mut words = Vec::new();
    let mut word = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let ends = !c.is_alphanumeric() || is_boundary_at(&chars, i, &word);
        if ends && !word.is_empty() {
            words.push(word);
            word = String::new();
        }
        if c.is_alphanumeric() {
            for low in c.to_lowercase() {
                word.push(if low == 'ё' { 'е' } else { low });
            }
        }
        i += 1;
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

fn is_boundary_at(chars: &[char], at: usize, word: &str) -> bool {
    !word.is_empty() && is_boundary(chars, at)
}

/// Свободный текст и запросы приводятся так же, как имена.
pub fn fold_text(text: &str) -> String {
    text.to_lowercase().replace('ё', "е")
}

/// Объект-владелец модуля: вид и имя в NFC, как в метаданных. `None` — модуль не принадлежит объекту.
pub fn object_from_module_path(path: &str) -> Option<(&'static str, String)> {
    let path = path.replace('\\', "/");
    let mut kind = None;
    for part in path.split('/') {
        if let Some(kind) = kind {
            return Some((kind, nfc(part)));
        }
        for (folder, meta_type) in MODULE_FOLDERS {
            if part == *folder {
                kind = Some(*meta_type);
            }
        }
    }
    None
}

/// Комментарий над процедурой, не длиннее 240 символов. `line_start` считается с
/// единицы. Директивы и линейки из `/`, `=`, `-`, `*` пропускаются.
pub fn extract_leading_comment(lines: &[&str], line_start: usize) -> Option<String> {
    if line_start < 2 || line_start - 2 >= lines.len() {
        return None;
    }
    let mut collected: Vec<&str> = Vec::new();
    let mut at = line_start - 1;
    while at > 0 {
        at -= 1;
        // Метка порядка байтов стоит в начале модуля Конфигуратора.
        let line = lines[at].trim_start_matches('\u{feff}').trim();
        if line.starts_with("//") {
            let body = line.trim_start_matches('/').trim();
            if !is_ruler(body) {
                collected.push(body);
            }
        } else if !line.starts_with('&') {
            break;
        }
    }
    if collected.is_empty() {
        return None;
    }
    collected.reverse();
    let mut out = String::new();
    let mut count = 0;
    for c in collected.join(" ").chars() {
        if count == 240 {
            break;
        }
        out.push(c);
        count += 1;
    }
    Some(out)
}

fn is_ruler(text: &str) -> bool {
    for c in text.chars() {
        if c != '=' && c != '-' && c != '*' && c != '/' {
            return false;
        }
    }
    true
}

/// Фразы через запятую, без повторов.
pub fn build_terms(
    name: &str,
    object: Option<&str>,
    synonym: Option<&str>,
    comment: Option<&str>,
) -> String {
    let phrases = [
        split_identifier(name).join(" "),
        split_identifier(object.unwrap_or("")).join(" "),
        fold_text(synonym.unwrap_or("")),
        fold_text(comment.unwrap_or("")),
    ];
    let mut parts: Vec<&str> = Vec::new();
    for phrase in &phrases {
        if !phrase.is_empty() && !contains(&parts, phrase.as_str()) {
            parts.push(phrase.as_str());
        }
    }
    parts.join(", ")
}

/// Непустые синонимы объектов по полному имени.
pub type Synonyms = HashMap<String, String>;

pub fn synonyms(objects: &[MetadataObject]) -> Synonyms {
    let mut out = Synonyms::new();
    for object in objects {
        if let Some(synonym) = &object.synonym {
            if !synonym.is_empty() {
                out.insert(object.full_name.clone(), synonym.clone());
            }
        }
    }
    out
}

/// Синоним объекта, которому принадлежит модуль `path`.
pub fn synonym_of<'a>(synonyms: &'a Synonyms, path: &str) -> Option<&'a str> {
    let (meta_type, name) = object_from_module_path(path)?;
    let synonym = synonyms.get(format!("{meta_type}.{name}").as_str())?;
    Some(synonym.as_str())
}

/// Слова процедур модуля BSL. У процедур с одним именем (ветки `#Если`) остаётся первая.
pub fn terms_of_module(index: &Index, at: usize, synonym: Option<&str>) -> Vec<ProcedureTerms> {
    let mut out = Vec::new();
    let file = &index.files[at];
    if file.functions == 0 || !is_bsl_module(file.path.as_str()) {
        return out;
    }
    let object = object_from_module_path(file.path.as_str());
    let owner = match &object {
        Some((_, name)) => Some(name.as_str()),
        None => None,
    };
    let big = text_beyond_limit(index, file);
    let known = index.text(at);
    let content = match &big {
        Some(text) => text.as_str(),
        None => known.as_str(),
    };
    let mut lines = Vec::new();
    for line in content.lines() {
        lines.push(line);
    }
    let signature = Name::from(MECH_SIGNATURE);
    let mut seen: HashSet<&str> = HashSet::new();
    let rows = index.rows(at);
    for function in &rows.functions {
        let comment = extract_leading_comment(&lines, function.line_start);
        let terms = build_terms(function.name.as_str(), owner, synonym, comment.as_deref());
        if !terms.is_empty() && seen.insert(function.name.as_str()) {
            out.push(ProcedureTerms {
                proc_key: Name::from(format!("{}::{}", file.path, function.name)),
                terms: Name::from(terms),
                signature: signature.clone(),
            });
        }
    }
    out
}

/// Слова всех процедур по порядку файлов; их число по файлам остаётся в `data.files`.
pub fn procedure_terms(index: &Index, data: &mut BslData) -> Vec<ProcedureTerms> {
    let synonyms = synonyms(&data.objects);
    let mut out = Vec::new();
    for file in &mut data.files {
        if let Some(at) = index.find(file.path.as_str()) {
            let synonym = synonym_of(&synonyms, file.path.as_str());
            let mut rows = terms_of_module(index, at, synonym);
            file.terms = rows.len();
            out.append(&mut rows);
        }
    }
    out
}
