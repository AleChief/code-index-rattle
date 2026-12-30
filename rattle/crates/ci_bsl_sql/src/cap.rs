//! Предел размера ответа: самые тяжёлые списки укорачиваются вдвое, пока он не уложится.

use crate::hints::{object, text};
use ci_bsl_tools::pages;
use ci_json::Json;

const HINT: &str = "Ответ усечён до лимита размера ([mcp].max_response_bytes) во избежание \
сброса в файл на стороне клиента. Самые длинные массивы сокращены — рядом с каждым `<ключ>_total` \
(исходное число элементов) и `<ключ>_truncated`. Нужен полный перечень — запросите точечно \
(по конкретному имени/фильтру) либо поднимите [mcp].max_response_bytes.";

const STEPS: usize = 256;

fn field<'a>(target: &'a mut Json, key: &str) -> Option<&'a mut Json> {
    if let Json::Object(fields) = target {
        for field in fields.iter_mut() {
            if field.0 == key {
                return Some(&mut field.1);
            }
        }
    }
    None
}

fn set(target: &mut Json, key: String, value: Json) {
    if let Some(old) = field(target, key.as_str()) {
        *old = value;
    } else if let Json::Object(fields) = target {
        fields.push((key, value));
    }
}

/// Объект, в котором лежит список `key`.
fn owner<'a>(result: &'a mut Json, key: &str) -> Option<&'a mut Json> {
    if key == "results" {
        field(result, "terms_fallback")
    } else {
        Some(result)
    }
}

/// Самый тяжёлый список длиннее одного элемента; из равных — первый по имени ключа.
fn heaviest(result: &mut Json) -> Option<(&'static str, usize)> {
    let mut best = None;
    let mut size = 0;
    for key in [
        "columns",
        "did_you_mean",
        "normalized_literals",
        "rows",
        "results",
    ] {
        let list = match owner(result, key) {
            Some(owner) => owner.get(key),
            None => continue,
        };
        if let Some(Json::Array(items)) = list {
            let own = list.map_or(0, |list| list.to_text().len());
            if items.len() > 1 && own > size {
                size = own;
                best = Some((key, items.len()));
            }
        }
    }
    best
}

fn shorten(result: &mut Json, budget: usize) -> bool {
    let mut any = false;
    let mut step = 0;
    while budget > 0 && step < STEPS && result.to_text().len() > budget {
        step += 1;
        let (key, count) = match heaviest(result) {
            Some(found) => found,
            None => break,
        };
        let owner = match owner(result, key) {
            Some(owner) => owner,
            None => break,
        };
        let is_cut = match field(owner, key) {
            Some(Json::Array(items)) => ci_tools::page::halve(items, 0),
            None | Some(_) => false,
        };
        if !is_cut {
            break;
        }
        let total = format!("{key}_total");
        if owner.get(total.as_str()).is_none() {
            set(owner, total, Json::Int(count as i64));
        }
        set(owner, format!("{key}_truncated"), Json::Bool(true));
        any = true;
    }
    any
}

fn list_len(result: &Json, key: &str) -> usize {
    match result.get(key) {
        Some(Json::Array(items)) => items.len(),
        _ => 0,
    }
}

/// Продолжение ответа, у которого осталось `shown` строк из `count`: без поправки следующая
/// страница началась бы за срезанными строками.
fn turn_page(result: &mut Json, count: usize, shown: usize) {
    let known = result.get("page").cloned().unwrap_or(Json::Null);
    let offset = match known.get("offset") {
        Some(Json::Int(offset)) => usize::try_from(*offset).unwrap_or(0),
        _ => 0,
    };
    // Сколько строк всего, известно, только если ниже их уже нет.
    let total = match known.get("has_more") {
        Some(Json::Bool(true)) => None,
        _ => Some(offset + count),
    };
    let mut page = pages::block(offset, shown, total, Some(offset + shown), pages::no_pin());
    if let Some(note) = known.get("note") {
        set(&mut page, "note".to_string(), note.clone());
    }
    set(result, "page".to_string(), page);
}

/// Обёртка ответа; `budget` 0 — без предела.
pub fn wrap(mut result: Json, budget: usize) -> Json {
    let count = list_len(&result, "rows");
    let shortened = shorten(&mut result, budget);
    let shown = list_len(&result, "rows");
    if shown != count {
        turn_page(&mut result, count, shown);
    }
    let mut fields = vec![("result", result)];
    if shortened {
        fields.push(("response_truncated", Json::Bool(true)));
        fields.push(("response_truncated_hint", text(HINT)));
    }
    object(fields)
}
