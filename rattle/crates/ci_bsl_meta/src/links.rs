//! Рёбра графа связей данных: на что ссылаются типы реквизитов объекта.

use std::collections::BTreeSet;

/// Больше целей у одного поля — ребро одно, в узел `*Multiple`.
const MAX_TARGETS: usize = 30;

/// Свойство отчёта, значение которого — имя его основного макета СКД.
pub const MAIN_SCHEMA: &str = "MainDataCompositionSchema";

/// Ребро без владельца: его добавляет вызывающий.
#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    /// `Контрагент`, `Товары.Номенклатура`; у движений и владельцев пусто.
    pub from_path: String,
    /// `Catalog.Контрагенты` или обобщённая цель: `*CatalogRef`, `*AnyRef`,
    /// `*DefinedType.X`.
    pub to_object: String,
    /// `attr`, `tabular_attr`, `register_dim`, `addressing_attr`, `value_type`,
    /// `recorder`, `owner`, `metadata_property`.
    pub link_kind: &'static str,
    /// Поле составного типа.
    pub is_composite: bool,
    /// Обобщённая цель: обход графа на ней кончается.
    pub is_universal: bool,
}

/// Ребро на объект, названный прямо в свойстве.
pub fn direct(from_path: &str, to_object: &str, link_kind: &'static str) -> Edge {
    Edge {
        from_path: from_path.to_string(),
        to_object: to_object.to_string(),
        link_kind,
        is_composite: false,
        is_universal: false,
    }
}

/// Цель ссылочного типа и признак обобщённости. Примитивы и типы платформы — `None`.
pub fn classify_type(name: &str) -> Option<(String, bool)> {
    let rest = name.trim().strip_prefix("cfg:")?;
    if rest == "AnyRef" {
        return Some(("*AnyRef".to_string(), true));
    }
    if let Some(defined) = rest.strip_prefix("DefinedType.") {
        if defined.is_empty() {
            return None;
        }
        return Some((format!("*DefinedType.{defined}"), true));
    }
    match rest.find('.') {
        Some(at) => {
            let kind = rest[..at].strip_suffix("Ref")?;
            let object = &rest[at + 1..];
            if kind.is_empty() || object.is_empty() {
                return None;
            }
            // Точка маршрута — часть бизнес-процесса, своего объекта у неё нет.
            if kind == "BusinessProcessRoutePoint" {
                return Some((format!("BusinessProcess.{object}"), false));
            }
            Some((format!("{kind}.{object}"), false))
        }
        None => {
            let kind = rest.strip_suffix("Ref")?;
            if kind.is_empty() || kind == "Any" {
                Some(("*AnyRef".to_string(), true))
            } else {
                Some((format!("*{kind}Ref"), true))
            }
        }
    }
}

/// Рёбра одного поля: цели по возрастанию, без повторов.
pub fn push_field_edges(
    from_path: &str,
    link_kind: &'static str,
    types: &[String],
    out: &mut Vec<Edge>,
) {
    let mut targets: BTreeSet<(String, bool)> = BTreeSet::new();
    for name in types {
        if let Some(target) = classify_type(name.as_str()) {
            targets.insert(target);
        }
    }
    if targets.len() > MAX_TARGETS {
        out.push(Edge {
            from_path: from_path.to_string(),
            to_object: "*Multiple".to_string(),
            link_kind,
            is_composite: true,
            is_universal: true,
        });
        return;
    }
    let is_composite = targets.len() > 1;
    for (to_object, is_universal) in targets {
        out.push(Edge {
            from_path: from_path.to_string(),
            to_object,
            link_kind,
            is_composite,
            is_universal,
        });
    }
}

/// Рёбра типа значения характеристик: `from_path` всегда `Type`.
pub fn push_value_type_edges(types: &[String], out: &mut Vec<Edge>) {
    push_field_edges("Type", "value_type", types, out);
}
