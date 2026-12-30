//! `get_form_handlers` — обработчики событий одной формы или всех форм объекта.

use crate::BslRepo;
use crate::cap::{fold_to_budget, next_call_hint, wrap_error, wrap_with_meta};
use crate::common::{add_form_events, column_json, flag, request_budget};
use crate::externals::{canonical_object_name, external_namesakes, note_namesakes};
use crate::get_object_profile::increment;
use crate::get_object_structure::failure;
use crate::json::{count, object, printed_len, set, str_of, text, texts, usize_of};
use crate::names::{
    OBJECT_FOLDERS, by_bytes, meta_type_to_folder, name_key, nfc, normalize_object_ref,
};
use crate::pages;
use ci_bsl_base::MetadataForm;
use ci_bsl_store::Tables;
use ci_json::Json;
use ci_tools::Limits;

const TOOL: &str = "get_form_handlers";

pub fn run(repo: &BslRepo, args: &Json, limits: &Limits) -> Json {
    let owner = match str_of(args, "owner_full_name") {
        Some(owner) => normalize_object_ref(owner),
        None => return failure("missing required parameter 'owner_full_name' (string)"),
    };
    let budget = request_budget(args, limits).applied;
    let with_xml = flag(args, "include_event_xml", false);
    let list = pages::list_offset(args);
    let namesakes = external_namesakes(repo.data, owner.as_str());
    if !namesakes.is_empty() {
        if let Some(mut value) = namesakes_answer(repo, args, &namesakes, budget, list) {
            note_namesakes(&mut value, &namesakes);
            return wrap_with_meta(TOOL, value, Vec::new(), limits);
        }
    }
    let owner = canonical_object_name(repo.data, owner.as_str());
    let keys = form_owner_keys(repo.data, owner.as_str());
    match str_of(args, "form_name") {
        Some(form_name) => {
            let form_name = nfc(form_name);
            let value = match find_form(repo.data, &keys, form_name.as_str()) {
                Some(form) => one_form(repo, args, form, budget, list),
                None => form_not_found(repo, &keys, owner.as_str(), form_name.as_str()),
            };
            wrap_with_meta(TOOL, value, Vec::new(), limits)
        }
        None => {
            for key in &keys {
                let forms = forms_of(repo.data, key.as_str());
                if forms.is_empty() {
                    continue;
                }
                let mut rows = Vec::new();
                for form in forms {
                    rows.push((form.form_name.clone(), form_rows(repo, form, with_xml)));
                }
                let mut value = all_forms_response(key.as_str(), &rows, budget, repo.alias, list);
                if str_of(args, "element").is_some() {
                    let warning =
                        "element не применён: отбор по элементу работает только вместе с form_name";
                    set(&mut value, "warning", text(warning));
                }
                return wrap_with_meta(TOOL, value, Vec::new(), limits);
            }
            wrap_error(owner_not_found(owner.as_str(), repo.alias))
        }
    }
}

/// Форма, собранная по внешним обработкам с общим именем.
pub struct NamesakeForm {
    /// Первая обработка, у которой форма есть.
    pub owner: String,
    pub name: String,
    pub rows: Json,
}

/// Формы обработок-тёзок, одноимённые вместе. У каждого обработчика назван файл его формы:
/// по нему видно, чья она.
pub fn namesake_forms(
    repo: &BslRepo,
    namesakes: &[String],
    form_name: Option<&str>,
    with_xml: bool,
) -> Vec<NamesakeForm> {
    let wanted = form_name.map(name_key);
    let mut out: Vec<NamesakeForm> = Vec::new();
    for namesake in namesakes {
        let owner = match form_owner_keys(repo.data, namesake.as_str()).pop() {
            Some(owner) => owner,
            None => continue,
        };
        for form in forms_of(repo.data, owner.as_str()) {
            let key = name_key(form.form_name.as_str());
            if let Some(wanted) = &wanted {
                if *wanted != key {
                    continue;
                }
            }
            let mut rows = form_rows(repo, form, with_xml);
            let paths = crate::json::parse_texts(form.source_paths_json.as_str());
            let path = match paths.first() {
                Some(path) => text(path.as_str()),
                None => Json::Null,
            };
            if let Json::Array(handlers) = &mut rows {
                for handler in handlers.iter_mut() {
                    if str_of(handler, "source_path").is_none() {
                        set(handler, "source_path", path.clone());
                    }
                }
            }
            add_namesake_form(&mut out, owner.as_str(), form.form_name.as_str(), rows);
        }
    }
    out
}

fn add_namesake_form(forms: &mut Vec<NamesakeForm>, owner: &str, name: &str, rows: Json) {
    let key = name_key(name);
    for form in forms.iter_mut() {
        if name_key(form.name.as_str()) != key {
            continue;
        }
        if let Json::Array(more) = rows {
            match &mut form.rows {
                Json::Array(known) => known.extend(more),
                other => *other = Json::Array(more),
            }
        }
        return;
    }
    forms.push(NamesakeForm {
        owner: owner.to_string(),
        name: name.to_string(),
        rows,
    });
}

/// Ответ по формам тёзок. `None` — такой формы нет ни у одной: обычный ответ назовёт
/// имеющиеся.
fn namesakes_answer(
    repo: &BslRepo,
    args: &Json,
    namesakes: &[String],
    budget: usize,
    list: Option<usize>,
) -> Option<Json> {
    let form_name = str_of(args, "form_name");
    let with_xml = flag(args, "include_event_xml", false);
    let asked = form_name.map(nfc);
    let forms = namesake_forms(repo, namesakes, asked.as_deref(), with_xml);
    let owner = forms.first()?.owner.clone();
    let mut rows = Vec::new();
    for form in forms {
        rows.push((form.name, form.rows));
    }
    if form_name.is_some() && matches!(rows[0].1, Json::Array(_)) {
        let (name, handlers) = rows.swap_remove(0);
        let element = str_of(args, "element");
        let owner = owner.as_str();
        return Some(one_form_response(
            owner,
            name.as_str(),
            handlers,
            element,
            budget,
            repo.alias,
            list,
        ));
    }
    Some(all_forms_response(
        owner.as_str(),
        &rows,
        budget,
        repo.alias,
        list,
    ))
}

/// Под какими именами искать формы владельца: как передали и по папке выгрузки.
/// Если точных нет — имя из самих форм без учёта регистра.
fn form_owner_keys(data: &Tables, owner: &str) -> Vec<String> {
    let mut keys = vec![owner.to_string()];
    if let Some((meta_type, name)) = owner.split_once('.') {
        if let Some(folder) = meta_type_to_folder(meta_type) {
            let candidate = format!("{folder}.{name}");
            if candidate != owner {
                keys.push(candidate);
            }
        }
    }
    for form in data.forms() {
        if keys.contains(&form.owner_full_name) {
            return keys;
        }
    }
    let mut resolved = Vec::new();
    for key in keys {
        let key = name_key(key.as_str());
        let mut found: Option<&str> = None;
        for form in data.forms() {
            let name = form.owner_full_name.as_str();
            if name_key(name) != key {
                continue;
            }
            let better = match found {
                Some(known) => name.as_bytes() < known.as_bytes(),
                None => true,
            };
            if better {
                found = Some(name);
            }
        }
        if let Some(name) = found {
            resolved.push(name.to_string());
        }
    }
    resolved
}

fn forms_of<'a>(data: &'a Tables, owner: &str) -> Vec<&'a MetadataForm> {
    let mut out: Vec<&MetadataForm> = Vec::new();
    for form in data.forms() {
        if form.owner_full_name == owner {
            out.push(form);
        }
    }
    out.sort_by(|a, b| by_bytes(a.form_name.as_str(), b.form_name.as_str()));
    out
}

/// Форма по имени без учёта регистра; точное написание важнее.
fn find_form<'a>(data: &'a Tables, keys: &[String], name: &str) -> Option<&'a MetadataForm> {
    let wanted = name_key(name);
    for key in keys {
        let mut found: Option<&MetadataForm> = None;
        for form in forms_of(data, key.as_str()) {
            if form.form_name == name {
                return Some(form);
            }
            if found.is_none() && name_key(form.form_name.as_str()) == wanted {
                found = Some(form);
            }
        }
        if found.is_some() {
            return found;
        }
    }
    None
}

/// Обработчики формы либо объект с ошибкой, если её XML не разобран.
fn form_rows(repo: &BslRepo, form: &MetadataForm, with_xml: bool) -> Json {
    if form.parse_errors_json.is_some() {
        return object(vec![
            ("error", text("XML формы не разобран")),
            ("form_xml_errors", column_json(&form.parse_errors_json)),
        ]);
    }
    let mut rows = match column_json(&form.handlers_json) {
        Json::Array(rows) => rows,
        _ => Vec::new(),
    };
    if with_xml {
        let paths = crate::json::parse_texts(form.source_paths_json.as_str());
        add_form_events(repo, &mut rows, &paths);
    }
    Json::Array(rows)
}

fn owner_not_found(owner: &str, alias: &str) -> Json {
    object(vec![
        (
            "error",
            Json::String(format!("form not found: owner='{owner}', repo='{alias}'")),
        ),
        (
            "hint",
            text(
                "Владелец не найден в metadata_forms. Формат owner_full_name — \
             'Document.X' или 'Documents.X' (папка выгрузки). Проверьте имя \
             объекта через get_object_structure, список форм — \
             get_object_profile(sections=['forms']).",
            ),
        ),
    ])
}

fn form_not_found(repo: &BslRepo, keys: &[String], owner: &str, form_name: &str) -> Json {
    let mut available = Vec::new();
    for key in keys {
        for form in forms_of(repo.data, key.as_str()) {
            if available.len() < 50 {
                available.push(form.form_name.clone());
            }
        }
        if !available.is_empty() {
            break;
        }
    }
    if available.is_empty() {
        return owner_not_found(owner, repo.alias);
    }
    let error = format!(
        "form not found: owner='{owner}', form_name='{form_name}', repo='{}'",
        repo.alias
    );
    object(vec![
        ("error", Json::String(error)),
        ("available_forms", texts(&available)),
    ])
}

/// `Documents.X` → `Document.X`.
fn canonical_owner(owner: &str) -> String {
    if let Some((folder, name)) = owner.split_once('.') {
        for (known, kind) in OBJECT_FOLDERS.iter() {
            if *known == folder {
                return format!("{kind}.{name}");
            }
        }
        if folder == "ExternalDataProcessors" || folder == "ExternalReports" {
            return format!("{}.{name}", &folder[..folder.len() - 1]);
        }
    }
    owner.to_string()
}

fn len_of(value: &Json) -> usize {
    match value {
        Json::Array(items) => items.len(),
        _ => 0,
    }
}

fn kilobytes(bytes: usize) -> usize {
    (bytes + 512) / 1024
}

// ── Все формы ─────────────────────────────────────────────────────────────

fn form_entry(name: &str, rows: &Json, full: bool) -> Json {
    if let Json::Object(_) = rows {
        let mut out = rows.clone();
        set(&mut out, "form_name", text(name));
        return out;
    }
    if full {
        object(vec![("form_name", text(name)), ("handlers", rows.clone())])
    } else {
        object(vec![
            ("form_name", text(name)),
            ("handlers_count", count(len_of(rows))),
        ])
    }
}

/// Обработчики форм плоским списком. Форма без обработчиков и форма, чьи обработчики не
/// прочитаны, тоже дают запись: иначе список не отличал бы их от отсутствующих.
fn handler_items(forms: &[(String, Json)]) -> Vec<Json> {
    let mut items = Vec::new();
    for (name, rows) in forms {
        match rows {
            Json::Array(handlers) if handlers.is_empty() => items.push(object(vec![
                ("form_name", text(name.as_str())),
                ("handlers_count", count(0)),
            ])),
            Json::Array(handlers) => {
                for handler in handlers {
                    let mut item = handler.clone();
                    set(&mut item, "form_name", text(name.as_str()));
                    items.push(item);
                }
            }
            other => {
                let mut item = other.clone();
                set(&mut item, "form_name", text(name.as_str()));
                items.push(item);
            }
        }
    }
    items
}

/// Обработчики всех форм, а если не укладываются — перечень форм с числами. `list` —
/// смещение плоского списка, если просят его.
pub fn all_forms_response(
    owner: &str,
    forms: &[(String, Json)],
    budget: usize,
    alias: &str,
    list: Option<usize>,
) -> Json {
    let mut total = 0;
    let mut complete = true;
    let mut top_form = "";
    let mut top_count = 0;
    let mut map = Vec::new();
    let mut full = Vec::new();
    for (name, rows) in forms {
        let size = len_of(rows);
        total += size;
        if let Json::Array(_) = rows {
            if size >= top_count {
                top_count = size;
                top_form = name.as_str();
            }
        } else {
            complete = false;
        }
        map.push(form_entry(name.as_str(), rows, false));
        full.push(form_entry(name.as_str(), rows, true));
    }
    if let Some(offset) = list {
        let head = object(vec![
            ("owner_full_name", text(owner)),
            (
                "canonical_owner_full_name",
                Json::String(canonical_owner(owner)),
            ),
            ("forms_total", count(forms.len())),
            ("handlers_total", count(total)),
        ]);
        return pages::list_page(head, handler_items(forms), offset, budget);
    }
    let full = Json::Array(full);
    let full_bytes = printed_len(&full);
    let mut short = object(vec![
        ("owner_full_name", text(owner)),
        (
            "canonical_owner_full_name",
            Json::String(canonical_owner(owner)),
        ),
        ("forms", Json::Array(map)),
        ("forms_total", count(forms.len())),
        ("handlers_total", count(total)),
        ("handlers_included", Json::Bool(false)),
    ]);
    let mut whole = short.clone();
    set(&mut whole, "forms", full);
    set(&mut whole, "handlers_included", Json::Bool(complete));
    set(&mut short, "page", pages::first(None, pages::as_list()));
    if !top_form.is_empty() {
        let params = [
            ("repo", text(alias)),
            ("owner_full_name", text(owner)),
            ("form_name", text(top_form)),
        ];
        let hint = format!(
            "Формы отданы перечнем: {} форм, обработчиков всего {}, содержимое не включено \
             (целиком ≈{} КБ).\nОбработчики одной формы — 1 вызов:\n{}",
            forms.len(),
            total,
            kilobytes(full_bytes),
            next_call_hint(TOOL, &params)
        );
        set(&mut short, "hint", Json::String(hint));
    }
    fold_to_budget(whole, short, budget).0
}

// ── Одна форма ────────────────────────────────────────────────────────────

fn one_form(
    repo: &BslRepo,
    args: &Json,
    form: &MetadataForm,
    budget: usize,
    list: Option<usize>,
) -> Json {
    let with_xml = flag(args, "include_event_xml", false);
    let owner = form.owner_full_name.as_str();
    let name = form.form_name.as_str();
    let mut rows = form_rows(repo, form, with_xml);
    if let Json::Object(_) = rows {
        set(&mut rows, "owner_full_name", text(owner));
        set(
            &mut rows,
            "canonical_owner_full_name",
            Json::String(canonical_owner(owner)),
        );
        set(&mut rows, "form_name", text(name));
        set(&mut rows, "handlers_included", Json::Bool(false));
        return rows;
    }
    one_form_response(
        owner,
        name,
        rows,
        str_of(args, "element"),
        budget,
        repo.alias,
        list,
    )
}

/// Самый нагруженный элемент; при равенстве — последний по имени.
fn top_element(by_element: &Json) -> &str {
    let mut found = "";
    let mut most = 0;
    if let Json::Object(fields) = by_element {
        for (name, _) in fields {
            let size = usize_of(by_element, name.as_str()).unwrap_or(0);
            if !name.is_empty() && size >= most {
                most = size;
                found = name.as_str();
            }
        }
    }
    found
}

/// Обработчики формы, а если не укладываются — счётчики по её элементам.
pub fn one_form_response(
    owner: &str,
    form_name: &str,
    handlers: Json,
    element: Option<&str>,
    budget: usize,
    alias: &str,
    list: Option<usize>,
) -> Json {
    let total = len_of(&handlers);
    let mut shown = Vec::new();
    if let Json::Array(items) = handlers {
        let wanted = match element {
            Some(element) => Some(name_key(element)),
            None => None,
        };
        for item in items {
            let keep = match &wanted {
                Some(wanted) => name_key(str_of(&item, "element").unwrap_or("")) == *wanted,
                None => true,
            };
            if keep {
                shown.push(item);
            }
        }
    }
    if let Some(offset) = list {
        let head = object(vec![
            ("owner_full_name", text(owner)),
            (
                "canonical_owner_full_name",
                Json::String(canonical_owner(owner)),
            ),
            ("form_name", text(form_name)),
            ("handlers_total", count(total)),
        ]);
        let forms = [(form_name.to_string(), Json::Array(shown))];
        return pages::list_page(head, handler_items(&forms), offset, budget);
    }
    let mut by_element = object(Vec::new());
    for item in &shown {
        increment(&mut by_element, str_of(item, "element").unwrap_or(""));
    }
    let mut short = object(vec![
        ("owner_full_name", text(owner)),
        (
            "canonical_owner_full_name",
            Json::String(canonical_owner(owner)),
        ),
        ("form_name", text(form_name)),
        ("handlers_included", Json::Bool(false)),
        ("handlers_total", count(total)),
    ]);
    if element.is_some() {
        set(&mut short, "handlers_shown", count(shown.len()));
    }
    let page = pages::first(Some(shown.len()), pages::as_list());
    let shown = Json::Array(shown);
    let full_bytes = printed_len(&shown);
    let mut whole = short.clone();
    set(&mut whole, "handlers", shown);
    set(&mut whole, "handlers_included", Json::Bool(true));
    let params = [
        ("repo", text(alias)),
        ("owner_full_name", text(owner)),
        ("form_name", text(form_name)),
        ("element", text(top_element(&by_element))),
    ];
    let hint = format!(
        "Обработчики отданы счётчиками по элементам формы (ключ \"\" — события самой формы): \
         всего {}, целиком ≈{} КБ.\nОбработчики одного элемента — 1 вызов:\n{}",
        total,
        kilobytes(full_bytes),
        next_call_hint(TOOL, &params)
    );
    set(&mut short, "page", page);
    set(&mut short, "handlers_by_element", by_element);
    set(&mut short, "hint", Json::String(hint));
    fold_to_budget(whole, short, budget).0
}
