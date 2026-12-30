//! Кто вызывает процедуру без строки вызова в коде: формы, подписки на события,
//! перехваты расширений, соглашения платформы, регламентные задания, сервисы и обработчики,
//! имя которых код отдаёт платформе строкой.

use crate::BslRepo;
use crate::callbacks::callback_bindings;
use crate::common::{in_extension_dir, indexed_xml};
use crate::form_bindings::{form_bindings, form_bindings_of_module};
use crate::json::{count, object, parse, set, str_of, text, text_or_null};
use crate::names::{by_bytes, starts_like};
use crate::qualified_callers::places_in_any_case;
use ci_base::index::Ref;
use ci_base::rows::Function;
use ci_base::segment::Names;
use ci_bsl_base::MetadataModule;
use ci_bsl_graph::names::lower;
use ci_bsl_graph::platform_conventions::convention;
use ci_json::Json;
use ci_xml::{Event, Reader, local_name};

/// Записей одного вида в ответе.
const MAX_PER_KIND: usize = 5;
/// Сколько определений имени проверять на соглашение: `ПередЗаписью` носят сотни.
const CONVENTION_CANDIDATES: usize = 200;

/// Все привязки процедуры по имени.
pub fn declarative_bindings(repo: &BslRepo, name: &str) -> Vec<Json> {
    if name.is_empty() {
        return Vec::new();
    }
    let mut out = form_bindings(repo, name);
    out.append(&mut subscription_bindings(repo, name, None));
    out.append(&mut override_bindings(repo, name));
    out.append(&mut convention_bindings(repo, name));
    out.append(&mut callback_bindings(repo, name, None));
    out
}

/// Привязки процедуры, объявленной в файле `path`.
pub fn bindings_of_definition(repo: &BslRepo, name: &str, path: &str) -> Vec<Json> {
    let mut out = form_bindings_of_module(repo, name, path);
    out.append(&mut subscription_bindings(repo, name, Some(path)));
    if let Some(file) = repo.index.find(path) {
        for function in &repo.index.rows(file).functions {
            if function.name == name && function.override_type.is_some() {
                out.push(object(vec![
                    (
                        "caller",
                        Json::String(override_label(&function.override_target)),
                    ),
                    ("kind", text("extension_override")),
                    ("callee", text(name)),
                    ("path", text(path)),
                ]));
            }
        }
    }
    for found in function_overrides(repo, name, path) {
        let label = override_target_label(
            str_of(&found, "name").unwrap_or(""),
            str_of(&found, "override_type"),
        );
        out.push(object(vec![
            ("caller", Json::String(label)),
            ("kind", text("extension_override_target")),
            ("callee", text(name)),
            ("path", text(str_of(&found, "path").unwrap_or(""))),
        ]));
    }
    if let Some(reason) = convention(path, name) {
        out.push(convention_binding(name, path, reason));
    }
    out.append(&mut callback_bindings(repo, name, Some(path)));
    out
}

// ── Соглашения платформы ──────────────────────────────────────────────────

fn convention_binding(name: &str, path: &str, reason: &str) -> Json {
    object(vec![
        (
            "caller",
            Json::String(format!("Платформа вызывает по соглашению: {reason}")),
        ),
        ("kind", text("platform_convention")),
        ("callee", text(name)),
        ("path", text(path)),
        (
            "note",
            text(
                "Вызова в коде нет и быть не может — привязка держится на имени процедуры и виде модуля.",
            ),
        ),
    ])
}

/// Определения имени в любом регистре, в порядке путей.
fn definitions(repo: &BslRepo, name: &str) -> Vec<Ref> {
    places_in_any_case(repo.index, Names::Functions, name)
}

fn convention_bindings(repo: &BslRepo, name: &str) -> Vec<Json> {
    let mut out: Vec<Json> = Vec::new();
    let found = definitions(repo, name);
    let mut matched = 0;
    for function in found.iter().take(CONVENTION_CANDIDATES) {
        // Сверх предела соглашение уже не проверяется: каждое определение в счёт.
        if out.len() >= MAX_PER_KIND {
            matched += 1;
            continue;
        }
        let path = repo.index.files[function.file].path.as_str();
        if let Some(reason) = convention(path, name) {
            matched += 1;
            out.push(convention_binding(name, path, reason));
        }
    }
    if matched > out.len() && !out.is_empty() {
        let shown = out.len();
        out.push(object(vec![
            ("kind", text("platform_convention")),
            (
                "caller",
                Json::String(format!(
                    "Обработчиков платформы с этим именем больше: показаны первые {shown}"
                )),
            ),
            (
                "hint",
                Json::String(format!(
                    "Всего определений имени — {}; спросите про конкретный модуль (path_glob), чтобы увидеть нужный.",
                    found.len()
                )),
            ),
        ]));
    }
    out
}

/// Равенство имён без учёта регистра.
fn is_same_name(a: &str, b: &str) -> bool {
    a == b || lower(a) == lower(b)
}

// ── Подписки на события ───────────────────────────────────────────────────

/// Модуль-обработчик подписки: путь и объявлена ли в нём процедура.
fn handler_module(
    repo: &BslRepo,
    object_name: &str,
    name: &str,
    only: Option<&str>,
) -> Option<(String, bool)> {
    let mut best: Option<(bool, &MetadataModule, &String)> = None;
    for module in repo.data.modules() {
        if module.module_type != "Module" || module.object_name != object_name {
            continue;
        }
        let path = match &module.code_path {
            Some(path) if only.is_none() || only == Some(path.as_str()) => path,
            _ => continue,
        };
        let mut is_declared = false;
        if let Some(file) = repo.index.find(path.as_str()) {
            for function in &repo.index.rows(file).functions {
                is_declared = is_declared || is_same_name(function.name.as_str(), name);
            }
        }
        // Копия с процедурой раньше копии без неё, затем основа раньше расширений.
        let is_better = match &best {
            Some((declared, other, other_path)) => {
                let order = declared.cmp(&is_declared);
                let order = order.then(module.extension_name.cmp(&other.extension_name));
                order
                    .then(by_bytes(path.as_str(), other_path.as_str()))
                    .is_lt()
            }
            None => true,
        };
        if is_better {
            best = Some((is_declared, module, path));
        }
    }
    match best {
        Some((is_declared, _, path)) => Some((path.clone(), is_declared)),
        None => None,
    }
}

/// Подписки, чей обработчик — эта процедура. Модуль назван в самой подписке, поэтому
/// процедура с тем же именем в другом модуле сюда не попадает.
fn subscription_bindings(repo: &BslRepo, name: &str, only: Option<&str>) -> Vec<Json> {
    let mut found = Vec::new();
    for subscription in repo.data.subscriptions() {
        if is_same_name(subscription.handler_proc.as_str(), name) {
            found.push(subscription);
        }
    }
    found.sort_by(|a, b| {
        by_bytes(a.event.as_str(), b.event.as_str()).then(by_bytes(
            a.handler_module.as_str(),
            b.handler_module.as_str(),
        ))
    });
    let mut out: Vec<Json> = Vec::new();
    for subscription in found {
        if out.len() >= MAX_PER_KIND {
            out.push(object(vec![
                ("kind", text("subscription")),
                (
                    "caller",
                    Json::String(format!(
                        "Подписок на процедуру «{name}» больше {MAX_PER_KIND} — показаны первые"
                    )),
                ),
                (
                    "hint",
                    text("Полный список — в таблице event_subscriptions (bsl_sql)."),
                ),
            ]));
            break;
        }
        // Модуль записан и как `CommonModule.Имя`, и просто именем.
        let module = subscription.handler_module.as_str();
        let bare = module.strip_prefix("CommonModule.").unwrap_or(module);
        let plural = format!("CommonModules.{bare}");
        let mut place: Option<(String, bool)> = None;
        for object_name in [plural.as_str(), module] {
            if let Some(found) = handler_module(repo, object_name, name, only) {
                let is_declared = found.1;
                place = Some(found);
                if is_declared {
                    break;
                }
            }
        }
        if only.is_some() && place.is_none() {
            continue;
        }
        let sources = match &subscription.sources_json {
            Some(source) => parse(source.as_str()).unwrap_or(Json::Null),
            None => Json::Null,
        };
        let event = subscription.event.as_str();
        let label = format!("Подписка на событие «{event}» (платформа вызывает процедуру сама)");
        let mut record = object(vec![
            ("caller", Json::String(label)),
            ("kind", text("subscription")),
            ("callee", text(name)),
            ("event", text(event)),
            ("module", text(module)),
            ("sources", sources),
        ]);
        match place {
            Some((path, is_declared)) => {
                set(&mut record, "path", Json::String(path));
                if !is_declared {
                    let note = "Процедура с таким именем в модуле-обработчике не найдена — \
                                проверьте имя в подписке (возможно, модуль не в выгрузке).";
                    set(&mut record, "note", text(note));
                }
            }
            None => set(
                &mut record,
                "note",
                text("Модуль-обработчик не найден в индексе."),
            ),
        }
        out.push(record);
    }
    out
}

// ── Перехваты расширений ──────────────────────────────────────────────────

fn override_label(target: &Option<String>) -> String {
    format!(
        "Перехват расширением: платформа зовёт базовую процедуру «{}», исполняется эта",
        target.as_deref().unwrap_or("")
    )
}

fn override_target_label(name: &str, kind: Option<&str>) -> String {
    format!(
        "Процедура перехвачена расширением: «{name}» ({})",
        kind.unwrap_or("вид не указан")
    )
}

/// Перехваты в обе стороны: что перехватывает процедура и кто перехватывает её.
fn override_bindings(repo: &BslRepo, name: &str) -> Vec<Json> {
    let mut out = Vec::new();
    for at in definitions(repo, name) {
        if out.len() == MAX_PER_KIND {
            break;
        }
        let path = repo.index.files[at.file].path.as_str();
        let function = match repo.index.function(at) {
            Some(function) => function,
            None => continue,
        };
        if function.override_type.is_some() {
            out.push(object(vec![
                (
                    "caller",
                    Json::String(override_label(&function.override_target)),
                ),
                ("kind", text("extension_override")),
                ("callee", text(name)),
                ("override_target", text_or_null(&function.override_target)),
                ("override_type", text_or_null(&function.override_type)),
                ("path", text(path)),
            ]));
        }
    }
    for (file, function) in first_overriders(repo, name) {
        let kind = function.override_type.as_deref();
        let label = override_target_label(function.name.as_str(), kind);
        out.push(object(vec![
            ("caller", Json::String(label)),
            ("kind", text("extension_override_target")),
            ("callee", text(name)),
            ("extension_proc", text(function.name.as_str())),
            ("override_type", text_or_null(&function.override_type)),
            ("path", text(repo.index.files[file].path.as_str())),
        ]));
    }
    out
}

/// Первые `MAX_PER_KIND` перехватчиков процедуры: по пути файла, внутри файла — по
/// имени. Так их отдаёт указатель оригинала `(override_target, name)`, а его запрос
/// задаёт только порядок путей.
fn first_overriders(repo: &BslRepo, name: &str) -> Vec<(usize, Function)> {
    let places = places_in_any_case(repo.index, Names::Overriders, name);
    let mut out: Vec<(usize, Function)> = Vec::new();
    let mut at = 0;
    while at < places.len() && out.len() < MAX_PER_KIND {
        let file = places[at].file;
        let mut same_file = Vec::new();
        while at < places.len() && places[at].file == file {
            if let Some(function) = repo.index.function(places[at]) {
                same_file.push((file, function));
            }
            at += 1;
        }
        same_file.sort_by(|a, b| by_bytes(a.1.name.as_str(), b.1.name.as_str()));
        out.append(&mut same_file);
    }
    out.truncate(MAX_PER_KIND);
    out
}

fn is_override_of(function: &Function, name: &str) -> bool {
    match (&function.override_type, &function.override_target) {
        (Some(_), Some(target)) => is_same_name(target.as_str(), name),
        _ => false,
    }
}

fn area_of(module: &MetadataModule) -> &str {
    match &module.extension_name {
        Some(area) => area.as_str(),
        None => "",
    }
}

/// Принадлежит ли модуль основной конфигурации. Из одноимённых модулей разных областей
/// основа — тот, что в области с пустым именем, а без неё — единственный вне
/// расширений. Модуль, который есть в одной области, принадлежит ей самой.
fn is_base_module(repo: &BslRepo, full_name: &str, path: &str) -> bool {
    let mut copies: Vec<(&str, bool)> = Vec::new();
    for module in repo.data.modules() {
        if module.full_name == full_name {
            copies.push((area_of(module), module.code_path.as_deref() == Some(path)));
        }
    }
    if copies.len() > 1 {
        let mut has_root = false;
        for (area, _) in &copies {
            has_root = has_root || area.is_empty();
        }
        copies.retain(|copy| {
            if has_root {
                copy.0.is_empty()
            } else {
                !in_extension_dir(copy.0)
            }
        });
    }
    copies.len() == 1 && copies[0].1
}

/// Процедуры расширений, перехватывающие определение `name` в модуле `path`. Шестая
/// запись говорит, что перехватов больше пяти.
///
/// Модуль основы и расширения узнаётся по метаданным: одно имя процедуры привязало бы
/// и перехваты одноимённых процедур других модулей.
pub fn function_overrides(repo: &BslRepo, name: &str, path: &str) -> Vec<Json> {
    let mut found: Vec<(&str, usize, Function, &str)> = Vec::new();
    for base in repo.data.modules() {
        if base.code_path.as_deref() != Some(path) {
            continue;
        }
        for copy in repo.data.modules() {
            if copy.full_name != base.full_name
                || area_of(copy).is_empty()
                || copy.extension_name == base.extension_name
            {
                continue;
            }
            let file = match &copy.code_path {
                Some(copy_path) => match repo.index.find(copy_path.as_str()) {
                    Some(file) => file,
                    None => continue,
                },
                None => continue,
            };
            for function in &repo.index.rows(file).functions {
                if is_override_of(function, name) {
                    found.push((
                        repo.index.files[file].path.as_str(),
                        function.line_start,
                        function.clone(),
                        base.full_name.as_str(),
                    ));
                }
            }
        }
    }
    found.sort_by(|a, b| by_bytes(a.0, b.0).then(a.1.cmp(&b.1)));
    match found.first() {
        Some(first) if is_base_module(repo, first.3, path) => {}
        _ => return Vec::new(),
    }
    let mut out = Vec::new();
    for (place, line, function, _) in found.into_iter().take(MAX_PER_KIND + 1) {
        out.push(object(vec![
            ("name", text(function.name.as_str())),
            ("override_type", text_or_null(&function.override_type)),
            ("path", text(place)),
            ("line_start", count(line)),
        ]));
    }
    out
}

// ── Регламентные задания и сервисы ────────────────────────────────────────

/// Регламентные задания, чей метод — эта процедура общего модуля.
pub fn scheduled_job_bindings(repo: &BslRepo, path: &str, name: &str) -> Vec<Json> {
    let mut found: Option<&MetadataModule> = None;
    for module in repo.data.modules() {
        let owner = module.object_name.as_str();
        if module.code_path.as_deref() != Some(path)
            || module.module_type != "Module"
            || !(starts_like(owner, "CommonModules.") || starts_like(owner, "CommonModule."))
        {
            continue;
        }
        let is_first = match found {
            Some(other) => owner < other.object_name.as_str(),
            None => true,
        };
        if is_first {
            found = Some(module);
        }
    }
    let module = match found {
        Some(module) => module,
        None => return Vec::new(),
    };
    let short = match module.object_name.split_once('.') {
        Some((_, short)) => short,
        None => return Vec::new(),
    };
    let wanted = format!("{short}.{name}").to_lowercase();
    let mut jobs: Vec<&str> = Vec::new();
    for job in repo.data.objects() {
        if job.meta_type != "ScheduledJob" {
            continue;
        }
        let attributes = match &job.attributes_json {
            Some(source) => match parse(source.as_str()) {
                Some(attributes) => attributes,
                None => continue,
            },
            None => continue,
        };
        let method = match attributes.get("properties") {
            Some(properties) => str_of(properties, "MethodName")
                .unwrap_or("")
                .to_lowercase(),
            None => continue,
        };
        for prefix in ["commonmodule.", "commonmodules.", "общиймодуль."] {
            if let Some(method) = method.strip_prefix(prefix) {
                if method == wanted {
                    jobs.push(job.full_name.as_str());
                }
                break;
            }
        }
    }
    if jobs.is_empty() || !is_base_module(repo, module.full_name.as_str(), path) {
        return Vec::new();
    }
    jobs.sort();
    let mut out = Vec::new();
    for job in jobs {
        out.push(object(vec![
            ("kind", text("scheduled_job")),
            ("caller", text(job)),
            ("path", text(path)),
        ]));
    }
    out
}

/// HTTP- или веб-сервис, чьё описание рядом с модулем называет эту процедуру.
pub fn service_bindings(repo: &BslRepo, path: &str, name: &str) -> Option<Json> {
    let (parent, _) = path.rsplit_once('/')?;
    let (dir, descriptor) = match parent.strip_suffix("/Ext") {
        Some(dir) => (dir, format!("{dir}.xml")),
        None => {
            let (_, object) = parent.rsplit_once('/')?;
            (parent, format!("{parent}/{object}.mdo"))
        }
    };
    let (category_dir, service) = dir.rsplit_once('/')?;
    let category = match category_dir.rsplit_once('/') {
        Some((_, category)) => category,
        None => category_dir,
    };
    let (kind, tag) = match category {
        "HTTPServices" => ("http_service", "Handler"),
        "WebServices" => ("web_service", "ProcedureName"),
        _ => return None,
    };
    let xml = indexed_xml(repo, descriptor.as_str())?;
    if !names_handler(xml.as_str(), tag, name) {
        return None;
    }
    Some(object(vec![
        ("kind", text(kind)),
        ("caller", Json::String(format!("{category}.{service}"))),
        ("path", text(path)),
        ("descriptor", Json::String(descriptor)),
    ]))
}

/// Есть ли в описании элемент `tag` с именем процедуры.
fn names_handler(xml: &str, tag: &str, name: &str) -> bool {
    let mut reader = Reader::new(xml);
    let wanted = name.to_lowercase();
    loop {
        let element = match reader.next() {
            Ok(Event::Start { name, .. }) => name,
            Ok(Event::Eof) | Err(_) => return false,
            Ok(_) => continue,
        };
        if !local_name(element.as_str()).eq_ignore_ascii_case(tag) {
            continue;
        }
        if let Ok((start, end)) = reader.read_to_end(element.as_str()) {
            if reader.source()[start..end].trim().to_lowercase() == wanted {
                return true;
            }
        }
    }
}
