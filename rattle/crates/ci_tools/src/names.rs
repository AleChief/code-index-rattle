//! Имя символа из запроса: как оно записано в индексе и чьё это полное имя.

use crate::source::Source;
use crate::store::{self, Kind, path_of};
use ci_base::index::{Index, Ref};
use ci_base::types::operator_name;

/// Имя операции C++ из запроса в том виде, в каком его пишет разбор, вместе с классом
/// впереди: `Vec::operator ++`. `None` — это не операция.
pub fn canonical_operator(name: &str) -> Option<String> {
    const WORD: &str = "operator";
    let name = name.trim();
    let at = name.find(WORD)?;
    let owner = &name[..at];
    let tail = &name[at + WORD.len()..];
    if !owner.is_empty() && !owner.ends_with("::") {
        return None;
    }
    let next = tail.chars().next()?;
    if tail.trim().is_empty() || next.is_alphanumeric() || next == '_' {
        return None;
    }
    Some(format!("{owner}{}", operator_name(&name[at..])))
}

/// Имя операции C++ так, как оно записано в индексе: `operator <<` ищется как `operator<<`.
/// Прочие имена и имя, которое есть в индексе как написано, не меняются.
pub fn indexed_symbol(index: &Index, name: &str) -> String {
    match canonical_operator(name) {
        Some(canonical) if canonical != name && !store::symbol_known(index, name, None) => {
            canonical
        }
        _ => name.to_string(),
    }
}

/// Запрос поиска: имя операции — в том виде, в каком оно записано. Запрос из слов остаётся
/// как есть: `operator + docs` — не имя операции.
pub fn searched_symbol(index: &Index, query: &str) -> String {
    match canonical_operator(query) {
        Some(name) if store::symbol_known(index, name.as_str(), None) => name,
        _ => query.to_string(),
    }
}

/// Определения по точному имени, а у 1С или без находок — и в другом регистре.
pub fn definitions(index: &Index, kind: Kind, name: &str, any_case: bool) -> Vec<Ref> {
    let mut rows = store::by_name(index, kind, name);
    if rows.is_empty() || any_case {
        let exact = rows.len();
        for at in store::by_name_any_case(index, kind, name) {
            if !rows[..exact].contains(&at) {
                rows.push(at);
            }
        }
    }
    rows
}

/// Функции по полному имени, каким его отдают другие инструменты: `Тип::метод`,
/// `путь::Метод`, `[Вид.]Объект.Метод` (граф вызовов 1С). Подходит несколько — все.
pub fn functions_by_full_name(source: &Source, name: &str) -> Vec<Ref> {
    let index = source.index;
    let qualified = store::find_symbol(index, name, None).functions;
    if !qualified.is_empty() {
        return qualified;
    }
    let mut out = Vec::new();
    if let Some((owner, short)) = name.rsplit_once("::") {
        let owner = owner.to_lowercase();
        for at in definitions(index, Kind::Function, short, source.is_bsl()) {
            if path_of(index, at.file).to_lowercase() == owner {
                out.push(at);
            }
        }
        return out;
    }
    let Some((owner, short)) = name.rsplit_once('.') else {
        return out;
    };
    // Вид (`Справочники.`) не сверяется: в пути он назван иначе (`Catalogs`).
    let object = match owner.rsplit_once('.') {
        Some((_, object)) => object,
        None => owner,
    };
    let folder = format!("/{}/", object.to_lowercase());
    // Другое написание нужно и при точном совпадении: оно может быть в чужом модуле.
    for at in definitions(index, Kind::Function, short, true) {
        let path = path_of(index, at.file).to_lowercase();
        if path.ends_with(".bsl") && path.contains(folder.as_str()) {
            out.push(at);
        }
    }
    out
}
