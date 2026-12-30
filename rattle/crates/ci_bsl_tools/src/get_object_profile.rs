//! `get_object_profile` — паспорт объекта за один вызов: структура, формы, модули,
//! связи данных и каналы обращений.

use crate::BslRepo;
use crate::cap::{fold_to_budget, next_call_hint, omit_oversize_sections, wrap_structural};
use crate::common::{
    add_descriptor_freshness, column_json, descriptor_paths, object_list_hint, object_row,
    object_value, request_budget, string_items,
};
use crate::externals::{canonical_object_name, external_namesakes, note_namesakes};
use crate::get_form_handlers::namesake_forms;
use crate::get_object_structure::failure;
use crate::json::{
    array_of, bool_of, count, get_mut, object, printed_len, remove, set, str_of, text,
    text_or_null, texts, usize_of,
};
use crate::names::{by_bytes, meta_type_to_folder, normalize_object_ref, starts_like};
use crate::pages;
use ci_bsl_base::{MetadataForm, MetadataModule};
use ci_bsl_store::Tables;
use ci_json::Json;
use ci_tools::Limits;
use std::cmp::Ordering;
use std::collections::HashSet;

const TOOL: &str = "get_object_profile";

struct Request {
    full_name: String,
    meta_type: String,
    name: String,
    /// Внешние обработки с этим же именем; пусто, если имя у одного объекта.
    namesakes: Vec<String>,
    sections: Vec<String>,
    expand_handlers: bool,
    expand_modules: bool,
    budget: usize,
    /// Потолок сервера на один ответ.
    hard: usize,
}

impl Request {
    /// Пустой список секций — все.
    fn wants(&self, section: &str) -> bool {
        if self.sections.is_empty() {
            return true;
        }
        for wanted in &self.sections {
            if wanted == section {
                return true;
            }
        }
        false
    }
}

pub fn run(repo: &BslRepo, args: &Json, limits: &Limits) -> Json {
    let asked = match object_value(args, "full_name") {
        Some(value) => normalize_object_ref(value),
        None => return failure("missing required parameter 'full_name' (string)"),
    };
    if !asked.contains('.') {
        let message = format!("full_name '{asked}' must be '<MetaType>.<Name>'");
        return failure(message.as_str());
    }
    let mut sections = Vec::new();
    for section in string_items(args, "sections") {
        sections.push(section.to_string());
    }
    let expand = string_items(args, "expand");
    let budget = request_budget(args, limits);
    let list = pages::list_offset(args);
    let namesakes = external_namesakes(repo.data, asked.as_str());
    let full_name = canonical_object_name(repo.data, asked.as_str());
    let (meta_type, name) = match full_name.split_once('.') {
        Some((meta_type, name)) => (meta_type.to_string(), name.to_string()),
        None => (String::new(), String::new()),
    };
    let request = Request {
        full_name,
        meta_type,
        name,
        namesakes,
        sections,
        expand_handlers: expand.contains(&"forms.handlers"),
        expand_modules: expand.contains(&"modules.list"),
        // Список режет страница, а не свёртка разделов.
        budget: if list.is_some() { 0 } else { budget.applied },
        hard: budget.hard,
    };
    let (mut value, folded) = assemble(repo, &request);
    note_namesakes(&mut value, &request.namesakes);
    if let Some(offset) = list {
        let items = flatten_profile(&mut value);
        let answer = pages::list_page(value, items, offset, budget.applied);
        return wrap_structural(answer, Vec::new(), false);
    }
    if bool_of(&value, "found") == Some(true) {
        add_descriptor_freshness(repo, &mut value);
    } else if let Some(hint) = object_list_hint(repo) {
        set(&mut value, "hint", text(hint));
    }
    let omitted = omit_oversize_sections(&mut value, effective_budget(&request));
    let paths = descriptor_paths(&value);
    let mut out = wrap_structural(value, paths, omitted);
    let has_folded = !folded.is_empty();
    if has_folded || omitted {
        set(&mut out, "page", pages::first(None, pages::as_list()));
    }
    if has_folded {
        set(&mut out, "sections_folded_hint", Json::String(folded));
    }
    if budget.requested.is_some() || has_folded {
        set(&mut out, "response_budget_applied", count(budget.applied));
    }
    out
}

/// Запись списка с именем раздела.
fn section_item(section: &str, item: Json) -> Json {
    let mut out = match item {
        Json::Object(_) => item,
        other => object(vec![("value", other)]),
    };
    set(&mut out, "section", text(section));
    out
}

fn take_items(value: &mut Json, key: &str) -> Vec<Json> {
    match remove(value, key) {
        Some(Json::Array(items)) => items,
        _ => Vec::new(),
    }
}

/// Паспорт плоским списком: обработчики форм, модули, строки структуры и связи — записями с
/// полем `section`. В `value` остаются имя объекта и счётчики.
fn flatten_profile(value: &mut Json) -> Vec<Json> {
    let mut items = Vec::new();
    for mut form in take_items(value, "forms") {
        let name = form.get("form_name").cloned().unwrap_or(Json::Null);
        let handlers = take_items(&mut form, "handlers");
        if handlers.is_empty() {
            let empty = object(vec![
                ("form_name", name.clone()),
                ("handlers_count", count(0)),
            ]);
            items.push(section_item("forms", empty));
        }
        for mut handler in handlers {
            set(&mut handler, "form_name", name.clone());
            items.push(section_item("forms", handler));
        }
    }
    for module in take_items(value, "modules") {
        items.push(section_item("modules", module));
    }
    for section in ["structure", "data_links"] {
        let mut kept = Vec::new();
        if let Some(Json::Object(fields)) = get_mut(value, section) {
            for (key, field) in std::mem::take(fields) {
                match field {
                    Json::Array(rows) => {
                        let place = format!("{section}.{key}");
                        for row in rows {
                            items.push(section_item(place.as_str(), row));
                        }
                    }
                    field => kept.push((key, field)),
                }
            }
            *fields = kept;
        } else {
            // Раздел, который не просили, оригинал отдаёт здесь пустым значением.
            set(value, section, Json::Null);
        }
    }
    items
}

/// `expand` поднимает предел до потолка сервера.
fn effective_budget(request: &Request) -> usize {
    if request.budget == 0 || !(request.expand_handlers || request.expand_modules) {
        request.budget
    } else {
        request.budget.max(request.hard)
    }
}

// ── Данные ────────────────────────────────────────────────────────────────

fn query_forms(data: &Tables, owner: &str) -> Vec<Json> {
    let mut rows: Vec<&MetadataForm> = Vec::new();
    for form in data.forms() {
        if form.owner_full_name == owner {
            rows.push(form);
        }
    }
    rows.sort_by(|a, b| by_bytes(a.form_name.as_str(), b.form_name.as_str()));
    let mut out = Vec::new();
    for form in rows {
        let mut handlers = column_json(&form.handlers_json);
        if handlers.is_null() && form.handlers_json.as_deref() != Some("null") {
            handlers = Json::Array(Vec::new());
        }
        out.push(object(vec![
            ("form_name", text(form.form_name.as_str())),
            ("handlers", handlers),
        ]));
    }
    out
}

fn forms_of_namesakes(repo: &BslRepo, namesakes: &[String]) -> Vec<Json> {
    let mut out = Vec::new();
    for form in namesake_forms(repo, namesakes, None, false) {
        let handlers = match form.rows {
            Json::Array(rows) => rows,
            _ => Vec::new(),
        };
        out.push(object(vec![
            ("form_name", Json::String(form.name)),
            ("handlers", Json::Array(handlers)),
        ]));
    }
    out
}

fn query_modules(data: &Tables, prefix: &str) -> Vec<Json> {
    let mut rows: Vec<&MetadataModule> = Vec::new();
    for module in data.modules() {
        if starts_like(module.full_name.as_str(), prefix) {
            rows.push(module);
        }
    }
    rows.sort_by(|a, b| match a.extension_name.cmp(&b.extension_name) {
        Ordering::Equal => by_bytes(a.module_type.as_str(), b.module_type.as_str()),
        other => other,
    });
    let mut out = Vec::new();
    for module in rows {
        out.push(object(vec![
            ("module_type", text(module.module_type.as_str())),
            ("object_id", text(module.object_id.as_str())),
            ("property_id", text(module.property_id.as_str())),
            ("config_version", text_or_null(&module.config_version)),
            ("code_path", text_or_null(&module.code_path)),
            ("extension_name", text_or_null(&module.extension_name)),
        ]));
    }
    out
}

/// Прибавить единицу к счётчику `key`.
pub fn increment(counts: &mut Json, key: &str) {
    let next = usize_of(counts, key).unwrap_or(0) + 1;
    set(counts, key, count(next));
}

fn add_sorted(names: &mut Vec<String>, name: &str) {
    let mut at = 0;
    while at < names.len() {
        match by_bytes(names[at].as_str(), name) {
            Ordering::Less => at += 1,
            Ordering::Equal => return,
            Ordering::Greater => break,
        }
    }
    names.insert(at, name.to_string());
}

fn query_data_links(data: &Tables, name: &str) -> Json {
    let mut by_kind = object(Vec::new());
    let mut total = 0;
    let mut incoming = 0;
    let mut writes_to = Vec::new();
    let mut written_by = Vec::new();
    for link in data.data_links() {
        let recorder = link.link_kind == "recorder";
        if link.from_object == name {
            if recorder {
                add_sorted(&mut writes_to, link.to_object.as_str());
            } else {
                total += 1;
                increment(&mut by_kind, link.link_kind.as_str());
            }
        }
        if link.to_object == name {
            if recorder {
                add_sorted(&mut written_by, link.from_object.as_str());
            } else {
                incoming += 1;
            }
        }
    }
    object(vec![
        ("out_total", count(total)),
        ("out_by_kind", by_kind),
        ("writes_to_registers", texts(&writes_to)),
        ("written_by_documents", texts(&written_by)),
        ("incoming_refs_count", count(incoming)),
    ])
}

/// Начинается ли имя с `prefix`, как в `LIKE 'prefix%'`: латиница без учёта регистра.
fn has_prefix(name: &str, prefix: &str) -> bool {
    match name.as_bytes().get(..prefix.len()) {
        Some(start) => start.eq_ignore_ascii_case(prefix.as_bytes()),
        None => false,
    }
}

/// Адреса всех процедур модулей объекта и его форм.
fn module_procedures(repo: &BslRepo, owner: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    let forms = format!("{owner}.Form.");
    for module in repo.data.modules() {
        let own =
            module.object_name == owner || has_prefix(module.object_name.as_str(), forms.as_str());
        let path = match &module.code_path {
            Some(path) if own => path.as_str(),
            _ => continue,
        };
        if let Some(file) = repo.index.find(path) {
            for function in &repo.index.rows(file).functions {
                out.insert(format!("{path}::{}", function.name));
            }
        }
    }
    out
}

/// Откуда индекс узнаёт об обращениях к объекту.
fn query_usage_channels(repo: &BslRepo, request: &Request, folder: Option<&str>) -> Json {
    let mut by_kind = object(Vec::new());
    let mut total = 0;
    // Объект в коде бывает записан другим регистром, поэтому отбор — по ключу.
    let key = request.full_name.to_lowercase();
    let templates = format!("{key}.template.");
    for usage in repo.data.code_usages() {
        if usage.object_ref_key == key
            || has_prefix(usage.object_ref_key.as_str(), templates.as_str())
        {
            total += 1;
            increment(&mut by_kind, usage.usage_kind.as_str());
        }
    }
    let mut entry_points = object(Vec::new());
    if let Some(folder) = folder {
        let owner = format!("{folder}.{}", request.name);
        let procedures = module_procedures(repo, owner.as_str());
        for edge in repo.data.call_graph() {
            if edge.call_type == "direct" {
                continue;
            }
            if let Some(callee) = &edge.callee_proc_key {
                if procedures.contains(callee.as_str()) {
                    increment(&mut entry_points, edge.call_type.as_str());
                }
            }
        }
    }
    object(vec![
        ("code_by_kind", by_kind),
        ("code_total", count(total)),
        ("platform_entry_points", entry_points),
        (
            "note",
            text(
                "Пустой канал не доказывает неиспользование: обращения к макетам лежат в строковых литералах, точки входа платформы — вне таблицы calls.",
            ),
        ),
    ])
}

// ── Сборка ────────────────────────────────────────────────────────────────

/// Собранные секции и числа, из которых складывается ответ любой подробности.
struct Parts {
    header: Json,
    forms_total: usize,
    handlers_total: usize,
    modules_total: usize,
}

fn handlers_count(form: &Json) -> usize {
    array_of(form, "handlers").len()
}

fn header(repo: &BslRepo, request: &Request) -> Json {
    let name = request.full_name.as_str();
    let mut out = object(vec![("full_name", text(name))]);
    let mut structure = Json::Null;
    match object_row(repo.data, name) {
        Some(row) => {
            set(&mut out, "found", Json::Bool(true));
            set(&mut out, "meta_type", text(row.meta_type.as_str()));
            set(&mut out, "name", text(row.name.as_str()));
            set(&mut out, "synonym", text_or_null(&row.synonym));
            structure = column_json(&row.attributes_json);
        }
        None => {
            set(&mut out, "found", Json::Bool(false));
            set(&mut out, "meta_type", text(request.meta_type.as_str()));
            set(&mut out, "name", text(request.name.as_str()));
            set(&mut out, "synonym", Json::Null);
        }
    }
    if request.wants("structure") {
        set(&mut out, "structure", structure);
    }
    out
}

fn build(
    request: &Request,
    parts: &Parts,
    forms: &[Json],
    handlers_included: bool,
    modules: &Json,
    modules_listed: bool,
) -> Json {
    let mut out = parts.header.clone();
    if request.wants("forms") {
        set(&mut out, "forms", Json::Array(forms.to_vec()));
        set(&mut out, "forms_total", count(parts.forms_total));
        set(
            &mut out,
            "forms_handlers_total",
            count(parts.handlers_total),
        );
        set(
            &mut out,
            "forms_handlers_included",
            Json::Bool(handlers_included),
        );
    }
    if request.wants("modules") {
        set(&mut out, "modules", modules.clone());
        set(&mut out, "modules_total", count(parts.modules_total));
        set(&mut out, "modules_listed", Json::Bool(modules_listed));
    }
    if !request.sections.is_empty() {
        set(&mut out, "sections_returned", texts(&request.sections));
        let known = vec![
            text("structure"),
            text("forms"),
            text("modules"),
            text("data_links"),
        ];
        set(&mut out, "sections_available", Json::Array(known));
    }
    out
}

/// Паспорт и подсказка о свёрнутых секциях (пустая — ничего не свёрнуто).
fn assemble(repo: &BslRepo, request: &Request) -> (Json, String) {
    let folder = meta_type_to_folder(request.meta_type.as_str());
    let mut forms = Vec::new();
    let mut modules = Vec::new();
    if let Some(folder) = &folder {
        if request.wants("forms") {
            forms = if request.namesakes.is_empty() {
                query_forms(repo.data, format!("{folder}.{}", request.name).as_str())
            } else {
                forms_of_namesakes(repo, &request.namesakes)
            };
        }
        if request.wants("modules") {
            modules = query_modules(repo.data, format!("{folder}.{}.", request.name).as_str());
        }
    }
    let mut head = header(repo, request);
    if request.wants("data_links") {
        let mut links = query_data_links(repo.data, request.full_name.as_str());
        let channels = query_usage_channels(repo, request, folder.as_deref());
        set(&mut links, "usage_channels", channels);
        set(&mut head, "data_links", links);
    }
    let mut by_type = object(Vec::new());
    for module in &modules {
        increment(&mut by_type, str_of(module, "module_type").unwrap_or("?"));
    }
    let modules_map = object(vec![("by_type", by_type)]);
    let mut handlers_total = 0;
    let mut forms_map = Vec::new();
    // Из форм с одинаковым числом обработчиков в подсказку идёт последняя.
    let mut top_form = String::new();
    let mut top_count = 0;
    for form in &forms {
        let handlers = handlers_count(form);
        let name = str_of(form, "form_name").unwrap_or("");
        handlers_total += handlers;
        if handlers >= top_count {
            top_count = handlers;
            top_form = name.to_string();
        }
        forms_map.push(object(vec![
            ("form_name", text(name)),
            ("handlers_count", count(handlers)),
        ]));
    }
    let parts = Parts {
        header: head,
        forms_total: forms.len(),
        handlers_total,
        modules_total: modules.len(),
    };
    let modules = Json::Array(modules);
    let modules_bytes = printed_len(&modules);
    let full = build(request, &parts, &forms, true, &modules, true);
    let forms_bytes = match full.get("forms") {
        Some(forms) => printed_len(forms),
        None => 4,
    };
    // Первой сворачивается секция, которую не просили подробно.
    let forms_first = !(request.expand_handlers && !request.expand_modules);
    let middle = if forms_first {
        build(request, &parts, &forms_map, false, &modules, true)
    } else {
        build(request, &parts, &forms, true, &modules_map, false)
    };
    let least = build(request, &parts, &forms_map, false, &modules_map, false);
    let budget = effective_budget(request);
    let (value, middle_used) = fold_to_budget(full, middle, budget);
    let (value, least_used) = fold_to_budget(value, least, budget);
    let (forms_folded, modules_folded) = if forms_first {
        (middle_used || least_used, least_used)
    } else {
        (least_used, middle_used || least_used)
    };
    let mut hints = Vec::new();
    if forms_folded {
        hints.push(forms_hint(
            repo,
            request,
            &parts,
            forms_bytes,
            top_form.as_str(),
        ));
    }
    if modules_folded {
        hints.push(modules_hint(
            repo,
            request,
            parts.modules_total,
            modules_bytes,
        ));
    }
    (value, hints.join("\n"))
}

fn modules_hint(repo: &BslRepo, request: &Request, total: usize, bytes: usize) -> String {
    let params = [
        ("repo", text(repo.alias)),
        ("full_name", text(request.full_name.as_str())),
        ("sections", Json::Array(vec![text("modules")])),
        ("expand", Json::Array(vec![text("modules.list")])),
    ];
    format!(
        "Модули отданы счётчиками по типам: всего {}, список не включён (целиком ≈{} КБ).\n\
         Полный список с UUID (для точек останова) — 1 вызов:\n{}",
        total,
        (bytes + 512) / 1024,
        next_call_hint(TOOL, &params)
    )
}

fn forms_hint(
    repo: &BslRepo,
    request: &Request,
    parts: &Parts,
    bytes: usize,
    top_form: &str,
) -> String {
    let one = [
        ("repo", text(repo.alias)),
        ("owner_full_name", text(request.full_name.as_str())),
        ("form_name", text(top_form)),
    ];
    let mut out = format!(
        "Формы отданы перечнем: {} форм, обработчиков всего {}, содержимое не включено \
         (целиком ≈{} КБ).\nОбработчики одной формы — 1 вызов:\n{}\n",
        parts.forms_total,
        parts.handlers_total,
        (bytes + 512) / 1024,
        next_call_hint("get_form_handlers", &one)
    );
    let suggested = (bytes / 1000 + 2) * 1000;
    if suggested <= request.hard {
        let all = [
            ("repo", text(repo.alias)),
            ("full_name", text(request.full_name.as_str())),
            ("expand", Json::Array(vec![text("forms.handlers")])),
            ("max_response_bytes", count(suggested)),
        ];
        out.push_str(
            format!(
                "Обработчики всех {} форм — 1 вызов:\n{}",
                parts.forms_total,
                next_call_hint(TOOL, &all)
            )
            .as_str(),
        );
    } else {
        out.push_str(
            format!(
                "Все формы разом не влезут даже в потолок сервера ({} байт) — берите по формам \
                 через get_form_handlers.",
                request.hard
            )
            .as_str(),
        );
    }
    out
}
