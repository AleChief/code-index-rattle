//! Источники подписки: подходит ли объект под явные типы, наборы типов и
//! определяемые типы.

use crate::json::parse;
use crate::names::{name_key, normalize_object_ref};
use ci_bsl_store::Tables;
use ci_json::Json;
use std::collections::{BTreeSet, HashMap};

/// Предел вложенности определяемых типов друг в друга.
const MAX_NESTED: usize = 32;

/// Состав подписки или определяемого типа.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SourceTypes {
    pub sources: Vec<String>,
    pub type_sets: Vec<String>,
    pub warnings: Vec<String>,
}

fn texts_within(value: &Json, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    for item in crate::json::array_of(value, key) {
        if let Some(found) = item.as_str() {
            out.push(found.to_string());
        }
    }
    out
}

impl SourceTypes {
    /// Члены состава: сначала типы, затем наборы (`true`).
    fn members(&self) -> Vec<(&str, bool)> {
        let mut out = Vec::new();
        for source in &self.sources {
            out.push((source.as_str(), false));
        }
        for set in &self.type_sets {
            out.push((set.as_str(), true));
        }
        out
    }
}

/// Область лежит в каталоге расширений.
pub fn is_extension(owner: &str) -> bool {
    crate::common::in_extension_dir(owner)
}

fn normalized(value: &str) -> String {
    let value = value.trim().trim_start_matches("cfg:");
    if let Some(name) = value.strip_prefix("ОпределяемыйТип.") {
        return format!("definedtype.{}", name.to_lowercase());
    }
    normalize_object_ref(value).to_lowercase()
}

/// Вид объекта и роль типа: `documentobject` → `document` и `object`.
fn family(kind: &str) -> (&str, Option<&'static str>) {
    if kind == "constantvaluemanager" {
        return ("constant", Some("manager"));
    }
    for suffix in ["recordset", "manager", "object", "ref"] {
        if let Some(base) = kind.strip_suffix(suffix) {
            return (base, Some(suffix));
        }
    }
    (kind, None)
}

fn known_family(kind: &str) -> bool {
    match kind {
        "document"
        | "catalog"
        | "informationregister"
        | "accumulationregister"
        | "accountingregister"
        | "calculationregister"
        | "chartofaccounts"
        | "chartofcharacteristictypes"
        | "chartofcalculationtypes"
        | "exchangeplan"
        | "businessprocess"
        | "task"
        | "documentjournal"
        | "enum"
        | "constant"
        | "report"
        | "dataprocessor"
        | "sequence"
        | "filtercriterion"
        | "recalculation" => true,
        _ => false,
    }
}

/// Подходит ли роль: незаданная — любая, кроме ссылки, которую надо просить явно.
fn role_fits(wanted: Option<&str>, role: Option<&str>) -> bool {
    (wanted.is_none() || wanted == role) && (role != Some("ref") || wanted == Some("ref"))
}

/// Совпадает ли явный тип источника с фильтром. Оба имени уже приведены.
fn exact_matches(entry: &str, filter: &str) -> bool {
    let (kind, name) = match entry.split_once('.') {
        Some(found) => found,
        None => return false,
    };
    let (base, role) = family(kind);
    match filter.split_once('.') {
        Some((wanted, wanted_name)) => {
            let (wanted_base, wanted_role) = family(wanted);
            name == wanted_name && base == wanted_base && role_fits(wanted_role, role)
        }
        None => name == filter && role != Some("ref"),
    }
}

/// Каким путём объект попал в источники подписки.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceMatch {
    pub via: &'static str,
    pub source: String,
    pub defined_type: Option<String>,
}

fn rank(found: &SourceMatch) -> usize {
    match found.via {
        "exact" => 0,
        "type_set" => 1,
        _ => 2,
    }
}

struct Definition {
    owner: String,
    types: SourceTypes,
}

/// Фильтр по объекту вместе с определяемыми типами конфигурации.
pub struct SourceResolver {
    filter: String,
    /// `filter`, приведённый ещё раз: оригинал делает так перед каждым сравнением.
    exact_filter: String,
    kind: Option<String>,
    name: String,
    definitions: Vec<Definition>,
    /// Имя типа строчными буквами → номера в `definitions`.
    by_name: HashMap<String, Vec<usize>>,
}

/// Вид объекта с таким именем, если он один.
fn only_kind(data: &Tables, name: &str) -> Option<String> {
    let mut found: Option<String> = None;
    for row in data.objects() {
        if row.name.to_lowercase() != name {
            continue;
        }
        let kind = row.meta_type.to_lowercase();
        match &found {
            Some(first) if *first != kind => return None,
            _ => found = Some(kind),
        }
    }
    found
}

impl SourceResolver {
    pub fn load(data: &Tables, filter: &str) -> SourceResolver {
        let filter = normalized(filter);
        let (kind, name) = match filter.split_once('.') {
            Some((kind, name)) => (Some(kind.to_string()), name.to_string()),
            None => (only_kind(data, filter.as_str()), filter.clone()),
        };
        let mut out = SourceResolver {
            exact_filter: normalized(filter.as_str()),
            filter,
            kind,
            name,
            definitions: Vec::new(),
            by_name: HashMap::new(),
        };
        for row in data.subscription_types() {
            let value = match parse(row.types_json.as_str()) {
                Some(value) => value,
                None => continue,
            };
            let types = SourceTypes {
                sources: texts_within(&value, "sources"),
                type_sets: texts_within(&value, "type_sets"),
                warnings: texts_within(&value, "warnings"),
            };
            out.define(row.owner.as_str(), row.name.as_str(), types, true);
        }
        if out.definitions.is_empty() {
            // В EDT состав определяемого типа уже лежит в паспорте объекта.
            for row in data.objects() {
                if row.meta_type != "DefinedType" {
                    continue;
                }
                let value = crate::common::column_json(&row.attributes_json);
                if let Some(Json::Array(_)) = value.get("value_types") {
                    let types = SourceTypes {
                        sources: texts_within(&value, "value_types"),
                        ..SourceTypes::default()
                    };
                    out.define("", row.name.as_str(), types, false);
                }
            }
        }
        out
    }

    fn define(&mut self, owner: &str, name: &str, types: SourceTypes, replace: bool) {
        let name = name.to_lowercase();
        if let Some(known) = self.by_name.get(&name) {
            for &at in known {
                if self.definitions[at].owner == owner {
                    if replace {
                        self.definitions[at].types = types;
                    }
                    return;
                }
            }
        }
        let at = self.definitions.len();
        self.definitions.push(Definition {
            owner: owner.to_string(),
            types,
        });
        self.by_name.entry(name).or_insert_with(Vec::new).push(at);
    }

    /// Объекта с видом из фильтра нет в перечне. Роль отбрасывается только у
    /// известного вида, остальные ищутся буквально.
    pub fn missing_qualified_object(&self, data: &Tables) -> bool {
        let (kind, name) = match self.filter.split_once('.') {
            Some(found) => found,
            None => return false,
        };
        let (base, _) = family(kind);
        let kind = if known_family(base) { base } else { kind };
        let key = name_key(format!("{kind}.{name}").as_str());
        for row in data.objects() {
            if ci_bsl_base::key(row.full_name.as_str()) == key {
                return false;
            }
        }
        true
    }

    /// Лучшее совпадение: явный тип, затем набор, затем определяемый тип.
    pub fn matches(
        &self,
        types: &SourceTypes,
        owner: &str,
        exact_only: bool,
        warnings: &mut BTreeSet<String>,
    ) -> Option<SourceMatch> {
        for warning in &types.warnings {
            warnings.insert(warning.clone());
        }
        let mut best: Option<SourceMatch> = None;
        for (value, is_set) in types.members() {
            if exact_only && (is_set || normalized(value).starts_with("definedtype.")) {
                continue;
            }
            let mut seen = Vec::new();
            let found = match self.match_value(value, is_set, owner, &mut seen, warnings) {
                Some(found) => found,
                None => continue,
            };
            if exact_only && found.via != "exact" {
                continue;
            }
            let better = match &best {
                Some(known) => rank(&found) < rank(known),
                None => true,
            };
            if better {
                best = Some(found);
            }
        }
        best
    }

    /// Определяемый тип из области подписки, иначе единственный из основной.
    fn definition(&self, name: &str, owner: &str) -> Option<usize> {
        let known = match self.by_name.get(name) {
            Some(known) => known,
            None => return None,
        };
        let mut base = Vec::new();
        for &at in known {
            if self.definitions[at].owner == owner {
                return Some(at);
            }
            if !is_extension(self.definitions[at].owner.as_str()) {
                base.push(at);
            }
        }
        if base.len() == 1 {
            return base.pop();
        }
        for at in base {
            if self.definitions[at].owner.is_empty() {
                return Some(at);
            }
        }
        None
    }

    fn match_defined(
        &self,
        value: &str,
        name: &str,
        owner: &str,
        seen: &mut Vec<usize>,
        warnings: &mut BTreeSet<String>,
    ) -> Option<SourceMatch> {
        let at = match self.definition(name, owner) {
            Some(at) => at,
            None => {
                warnings.insert(format!("unresolved or ambiguous defined type: {value}"));
                return None;
            }
        };
        // `seen` заодно ограничивает глубину взаимной рекурсии с `match_value`.
        if seen.len() >= MAX_NESTED || seen.contains(&at) {
            warnings.insert(format!("cyclic or too deeply nested defined type: {value}"));
            return None;
        }
        seen.push(at);
        let definition = &self.definitions[at];
        for warning in &definition.types.warnings {
            warnings.insert(warning.clone());
        }
        let mut matched = false;
        // Обходятся все члены: у каждого могут быть свои предупреждения.
        for (member, is_set) in definition.types.members() {
            let found = self.match_value(member, is_set, definition.owner.as_str(), seen, warnings);
            matched = matched || found.is_some();
        }
        seen.pop();
        if !matched {
            return None;
        }
        Some(SourceMatch {
            via: "defined_type",
            source: value.to_string(),
            defined_type: Some(value.trim_start_matches("cfg:").to_string()),
        })
    }

    fn match_value(
        &self,
        value: &str,
        is_set: bool,
        owner: &str,
        seen: &mut Vec<usize>,
        warnings: &mut BTreeSet<String>,
    ) -> Option<SourceMatch> {
        let entry = normalized(value);
        if let Some(name) = entry.strip_prefix("definedtype.") {
            return self.match_defined(value, name, owner, seen, warnings);
        }
        let (entry_kind, entry_name) = match entry.split_once('.') {
            Some((kind, name)) => (kind, Some(name)),
            None => (entry.as_str(), None),
        };
        let (base, role) = family(entry_kind);
        if !known_family(base) {
            if value.starts_with("cfg:") {
                warnings.insert(format!("unsupported source kind: {entry_kind}"));
            }
            return None;
        }
        let found = |via: &'static str| SourceMatch {
            via,
            source: value.to_string(),
            defined_type: None,
        };
        if entry_name.is_some() && !is_set {
            if exact_matches(entry.as_str(), self.exact_filter.as_str()) {
                return Some(found("exact"));
            }
            return None;
        }
        // Набор может называть и один явный тип.
        if let Some(name) = entry_name {
            if name != self.name {
                return None;
            }
        }
        let wanted = match &self.kind {
            Some(wanted) => wanted.as_str(),
            None => {
                warnings.insert("use a qualified source (for example Document.Name) to resolve type sets unambiguously".to_string());
                return None;
            }
        };
        let (wanted_base, wanted_role) = family(wanted);
        if base == wanted_base && role_fits(wanted_role, role) {
            Some(found("type_set"))
        } else {
            None
        }
    }
}
