//! Типы значений: цели ссылок и запись в нотации 1С
//! (`classify_type`, `pretty_types` и `edt_type_to_cfg` оригинала).

/// Цель ссылочного типа и признак обобщённой ссылки. Примитивы и платформенные
/// типы — `None`: в граф данных они не входят.
pub fn classify_type(text: &str) -> Option<(String, bool)> {
    let rest = text.trim().strip_prefix("cfg:")?;
    if rest == "AnyRef" {
        return Some(("*AnyRef".to_string(), true));
    }
    if let Some(name) = rest.strip_prefix("DefinedType.") {
        if name.is_empty() {
            return None;
        }
        return Some((format!("*DefinedType.{name}"), true));
    }
    match rest.split_once('.') {
        Some((kind_ref, name)) => {
            let kind = kind_ref.strip_suffix("Ref")?;
            if kind.is_empty() || name.is_empty() {
                return None;
            }
            // Точка маршрута принадлежит бизнес-процессу.
            if kind == "BusinessProcessRoutePoint" {
                return Some((format!("BusinessProcess.{name}"), false));
            }
            Some((format!("{kind}.{name}"), false))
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

/// Цели списка типов без повторов, по возрастанию.
pub fn targets_of(types: &[String]) -> Vec<(String, bool)> {
    let mut targets: Vec<(String, bool)> = Vec::new();
    for text in types {
        if let Some(target) = classify_type(text.as_str()) {
            targets.push(target);
        }
    }
    targets.sort_by(|a: &(String, bool), b: &(String, bool)| a.cmp(b));
    targets.dedup();
    targets
}

/// Тип из `.mdo` (без префикса) в записи Конфигуратора: `cfg:` или `xs:`.
pub fn edt_type_to_cfg(text: &str) -> String {
    let name = text.trim();
    match name {
        "String" => return "xs:string".to_string(),
        "Number" => return "xs:decimal".to_string(),
        "Boolean" => return "xs:boolean".to_string(),
        "Date" | "DateTime" | "Time" => return "xs:dateTime".to_string(),
        _ => {}
    }
    let reference =
        name.ends_with("Ref") || name.contains("Ref.") || name.starts_with("DefinedType.");
    if reference {
        format!("cfg:{name}")
    } else {
        name.to_string()
    }
}

fn reference_kind(kind: &str) -> String {
    let known = match kind {
        "Catalog" => "СправочникСсылка",
        "Document" => "ДокументСсылка",
        "Enum" => "ПеречислениеСсылка",
        "ChartOfCharacteristicTypes" => "ПланВидовХарактеристикСсылка",
        "ChartOfAccounts" => "ПланСчетовСсылка",
        "ChartOfCalculationTypes" => "ПланВидовРасчетаСсылка",
        "ExchangePlan" => "ПланОбменаСсылка",
        "BusinessProcess" => "БизнесПроцессСсылка",
        "BusinessProcessRoutePoint" => "ТочкаМаршрутаБизнесПроцессаСсылка",
        "Task" => "ЗадачаСсылка",
        "Any" => "ЛюбаяСсылка",
        _ => return format!("{kind}Ссылка"),
    };
    known.to_string()
}

fn pretty_type(text: &str) -> String {
    let name = text.trim();
    match name {
        "xs:string" => return "Строка".to_string(),
        "xs:decimal" => return "Число".to_string(),
        "xs:boolean" => return "Булево".to_string(),
        "xs:dateTime" | "xs:date" => return "Дата".to_string(),
        _ => {}
    }
    if let Some(rest) = name.strip_prefix("cfg:") {
        if let Some(defined) = rest.strip_prefix("DefinedType.") {
            return format!("ОпределяемыйТип.{defined}");
        }
        match rest.split_once('.') {
            Some((kind_ref, object)) => {
                if let Some(kind) = kind_ref.strip_suffix("Ref") {
                    return format!("{}.{}", reference_kind(kind), object);
                }
            }
            None => {
                if let Some(kind) = rest.strip_suffix("Ref") {
                    return reference_kind(kind);
                }
            }
        }
        return rest.to_string();
    }
    name.strip_prefix("v8:").unwrap_or(name).to_string()
}

/// Составной тип одной строкой через ` | `; соседние повторы схлопываются.
pub fn pretty_types(types: &[String]) -> String {
    if types.is_empty() {
        return "—".to_string();
    }
    let mut parts: Vec<String> = Vec::new();
    for text in types {
        parts.push(pretty_type(text.as_str()));
    }
    parts.dedup();
    parts.join(" | ")
}
