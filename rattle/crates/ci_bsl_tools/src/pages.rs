//! Страницы ответов инструментов 1С: договор и счёт — в `ci_tools::page`, здесь
//! ключи блока ставятся по возрастанию, как во всём ответе.

use crate::cap::cap_response;
use crate::json::{array_of, bool_of, count, get_mut, object, printed_len, set, usize_of};
use ci_json::Json;
use ci_tools::page::{self, PageInfo};

/// Пустой набор аргументов продолжения.
pub fn no_pin() -> Json {
    Json::Object(Vec::new())
}

pub fn block(
    offset: usize,
    shown: usize,
    total: Option<usize>,
    next: Option<usize>,
    pin: Json,
) -> Json {
    let mut out = page::block(offset, shown, total, next, pin);
    out.sort_keys();
    out
}

/// Блок ответа, где показаны только счётчики; содержимое — вызовом с `pin`.
pub fn first(total: Option<usize>, pin: Json) -> Json {
    block(0, 0, total, Some(0), pin)
}

/// Продолжение списком: `{"list": true}`.
pub fn as_list() -> Json {
    object(vec![("list", Json::Bool(true))])
}

/// Кладёт блок `page`; набор, отданный целиком, его не несёт.
pub fn put(info: &PageInfo, target: &mut Json) {
    let mut fields = Vec::new();
    info.put(&mut fields);
    for (key, mut value) in fields {
        value.sort_keys();
        set(target, key.as_str(), value);
    }
}

/// Смещение страницы списка: `offset` или `list=true`. `None` — просят обычный ответ.
pub fn list_offset(args: &Json) -> Option<usize> {
    let offset = page::requested_offset(args);
    if offset > 0 || bool_of(args, "list") == Some(true) {
        Some(offset)
    } else {
        None
    }
}

/// Плоский список `items` страницей не больше `budget` байт в ответе `head`.
pub fn list_page(head: Json, items: Vec<Json>, offset: usize, budget: usize) -> Json {
    let head = match head {
        Json::Object(fields) => fields,
        _ => Vec::new(),
    };
    let mut out = page::list_page(head, items, offset, budget);
    out.sort_keys();
    out
}

/// Списки, которые инструмент листает: смещение страницы считается по ним.
fn paged_lists(tool: &str) -> &'static [&'static str] {
    match tool {
        "bsl_sql" => &["rows"],
        "search_terms" => &["results"],
        "find_references" | "get_form_handlers" => &["items"],
        "get_event_subscriptions" => &["subscriptions"],
        "get_data_links" => &["in", "out"],
        "get_register_writers" => &["writers", "writes_to"],
        "get_role_rights" => &["roles", "objects"],
        _ => &[],
    }
}

/// Обе стороны, укороченные до `size` имён: смещение у них общее.
fn cut_sides(result: &Json, lists: &[&str], size: usize) -> Json {
    let mut out = result.clone();
    for key in lists {
        let len = array_of(result, key).len();
        if len <= size {
            continue;
        }
        if let Some(Json::Array(items)) = get_mut(&mut out, key) {
            items.truncate(size);
        }
        set(&mut out, format!("{key}_total").as_str(), count(len));
        set(
            &mut out,
            format!("{key}_truncated").as_str(),
            Json::Bool(true),
        );
    }
    out
}

/// Самое длинное начало сторон, с которым ответ умещается в `budget`.
fn fit_sides(result: &Json, lists: &[&str], budget: usize) -> Json {
    let mut low = 1;
    let mut high = 1;
    for key in lists {
        high = high.max(array_of(result, key).len());
    }
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        if printed_len(&cut_sides(result, lists, middle)) <= budget {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    cut_sides(result, lists, low)
}

/// Блок страницы списка `key`, который предел размера укоротил с `len` записей.
fn cut_page(tool: &str, key: &str, known: &Json, shown: usize, len: usize) -> Json {
    let offset = usize_of(known, "offset").unwrap_or(0);
    let total = match usize_of(known, "total") {
        Some(total) => Some(total),
        None if bool_of(known, "has_more") == Some(true) => None,
        None => Some(offset + len),
    };
    let pin = if tool == "get_data_links" {
        object(vec![("direction", Json::text(key))])
    } else {
        match known.get("pin") {
            Some(pin) => pin.clone(),
            None => no_pin(),
        }
    };
    block(offset, shown, total, Some(offset + shown), pin)
}

/// `cap_response` с поправкой страницы. Предел размера режет список уже после того, как
/// посчитано продолжение: без поправки следующая страница начиналась бы за срезанными
/// строками, и они терялись бы.
pub fn cap_page(tool: &str, result: &mut Json, budget: usize) -> bool {
    let lists = paged_lists(tool);
    let mut before = Vec::new();
    for key in lists {
        before.push(array_of(result, key).len());
    }
    let mut is_cut = false;
    if tool == "get_register_writers" && budget != 0 && printed_len(result) > budget {
        *result = fit_sides(result, lists, budget);
        is_cut = true;
    }
    let is_capped = cap_response(result, budget);
    if !is_cut && !is_capped {
        return false;
    }
    let known = match result.get("page") {
        Some(page) => page.clone(),
        None => Json::Null,
    };
    let mut pages = Vec::new();
    for (key, len) in lists.iter().zip(before) {
        let shown = array_of(result, key).len();
        if shown != len {
            pages.push(cut_page(tool, key, &known, shown, len));
        }
    }
    // У сторон с общим смещением продолжение одно.
    if tool == "get_register_writers" {
        pages.truncate(1);
    }
    let mut pages = pages.into_iter();
    if let Some(mut first) = pages.next() {
        if let Some(note) = known.get("note") {
            set(&mut first, "note", note.clone());
        }
        if let Some(second) = pages.next() {
            set(&mut first, "also", second);
        }
        set(result, "page", first);
    }
    true
}
