//! Сокращение самых тяжёлых массивов ответа, пока он не уложится в предел.

use crate::json::{count, set};
use ci_json::Json;

/// Глубже ответ не просматривается.
const DEPTH: usize = 64;
const STEPS: usize = 256;

/// Найденный массив: путь к нему (номера полей и элементов) и размер.
struct Heaviest {
    path: Vec<usize>,
    size: usize,
}

/// Обходит ответ в порядке ключей по байтам: при равном размере берётся первый.
fn walk(value: &Json, keyed: bool, path: &mut Vec<usize>, best: &mut Option<Heaviest>) {
    if path.len() >= DEPTH {
        return;
    }
    match value {
        Json::Array(items) => {
            if keyed && items.len() > 1 {
                let size = value.to_text().len();
                let better = match best {
                    Some(best) => size > best.size,
                    None => true,
                };
                if better {
                    *best = Some(Heaviest {
                        path: path.clone(),
                        size,
                    });
                }
            }
            let mut at = 0;
            while at < items.len() {
                path.push(at);
                walk(&items[at], false, path, best);
                path.pop();
                at += 1;
            }
        }
        Json::Object(fields) => {
            let mut at = 0;
            while at < fields.len() {
                path.push(at);
                walk(&fields[at].1, true, path, best);
                path.pop();
                at += 1;
            }
        }
        _ => {}
    }
}

/// Сокращает вдвое массив по пути `path[at..]` и ставит рядом с ним
/// `<ключ>_total` и `<ключ>_truncated`.
fn halve(value: &mut Json, path: &[usize], at: usize) -> bool {
    let place = match path.get(at) {
        Some(place) => *place,
        None => return false,
    };
    let last = at + 1 == path.len();
    match value {
        Json::Array(items) => match items.get_mut(place) {
            Some(item) if !last => halve(item, path, at + 1),
            _ => false,
        },
        Json::Object(fields) if last => halve_field(fields, place),
        Json::Object(fields) => match fields.get_mut(place) {
            Some(field) => halve(&mut field.1, path, at + 1),
            None => false,
        },
        _ => false,
    }
}

fn halve_field(fields: &mut Vec<(String, Json)>, place: usize) -> bool {
    let mut key = String::new();
    let mut size = 0;
    if let Some(field) = fields.get_mut(place) {
        key = field.0.clone();
        if let Json::Array(items) = &mut field.1 {
            size = items.len();
            if !crate::page::halve(items, 1) {
                return false;
            }
        }
    }
    if size < 2 {
        return false;
    }
    let total = format!("{key}_total");
    let mut known = false;
    for field in fields.iter() {
        if field.0 == total {
            known = true;
        }
    }
    if !known {
        set(fields, total.as_str(), count(size));
    }
    set(
        fields,
        format!("{key}_truncated").as_str(),
        Json::Bool(true),
    );
    true
}

/// Ужимает ответ до `budget` байт; 0 — без предела. `true` — ответ сокращён.
pub fn cap_response(value: &mut Json, budget: usize) -> bool {
    value.sort_keys();
    if budget == 0 {
        return false;
    }
    let mut is_cut = false;
    let mut step = 0;
    while step < STEPS && value.to_text().len() > budget {
        let mut best = None;
        walk(value, false, &mut Vec::new(), &mut best);
        match best {
            Some(best) => {
                if !halve(value, &best.path, 0) {
                    break;
                }
                is_cut = true;
                value.sort_keys();
            }
            None => break,
        }
        step += 1;
    }
    is_cut
}
