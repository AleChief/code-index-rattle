//! Поиск по набору репозиториев: общий предел находок, файлов и размера ответа. Часть
//! репозиториев может лежать на других машинах.

use crate::args::Args;
use crate::json::{count, get_mut, object, set, take};
use crate::page::restart_group;
use crate::remote::{Forwarded, MAX_TIME_MS, Request, Response};
use crate::scope::{Budget, Limits, Scope, Stop, Usage};
use crate::search_one;
use crate::source::Source;
use ci_base::index::Index;
use ci_json::Json;

const LIMIT_DEFAULT: usize = 100;
const LIMIT_MAX: usize = 500;
/// Объектов в ответе `get_object_structure`: и по умолчанию, и самое большее.
const OBJECTS_MAX: usize = 50;
/// Единственный инструмент 1С, который принимает `repos`.
const OBJECT: &str = "get_object_structure";
/// Меньше этого остатка репозиторий не просматривается.
const GROUP_MIN_BYTES: usize = 256;
/// Запас на служебные поля ответа и каждой группы.
const RESERVE_BYTES: usize = 512;
const INCOMPLETE_DEPTH: usize = 64;
/// Больше этого пометки о файлах срезанных строк в ответе не занимают.
const TRIMMED_ANNOTATIONS_BYTES: usize = 1024;

/// Инструменты, которые принимают `repos`.
pub fn is_multi(tool: &str) -> bool {
    matches!(
        tool,
        "find_symbol" | "grep_code" | "grep_text" | "list_files"
    )
}

/// Предел ответа набора в байтах.
fn response_bytes(args: &Json, limits: &Limits) -> Result<usize, String> {
    let asked = match args.get("max_response_bytes") {
        None => None,
        Some(Json::Int(value)) if *value > 0 => usize::try_from(*value).ok(),
        Some(_) => return Err("max_response_bytes должен быть положительным целым".to_string()),
    };
    let applied = limits.for_request(asked);
    if applied == 0 {
        Ok(Limits::standard().response_bytes)
    } else {
        Ok(applied)
    }
}

/// Сколько находок можно запросить у набора.
pub(crate) fn most_hits(tool: &str) -> usize {
    if tool == OBJECT {
        OBJECTS_MAX
    } else {
        LIMIT_MAX
    }
}

fn total_limit(tool: &str, args: &Json) -> Result<usize, String> {
    let most = most_hits(tool);
    match args.get("limit") {
        None => Ok(LIMIT_DEFAULT.min(most)),
        Some(Json::Int(value)) if *value > 0 && *value <= most as i64 => Ok(*value as usize),
        Some(_) => Err(format!("limit: допустимо 1–{most}")),
    }
}

/// Сколько находок в ответе одного репозитория.
pub(crate) fn shown_in(tool: &str, payload: &Json) -> usize {
    let result = match payload.get("result") {
        Some(result) => result,
        None => payload,
    };
    match tool {
        "list_files" => match result {
            Json::Array(items) => items.len(),
            _ => 0,
        },
        "find_symbol" => {
            let mut total = 0;
            for key in ["functions", "classes", "variables", "imports"] {
                if let Some(Json::Array(items)) = result.get(key) {
                    total += items.len();
                }
            }
            total
        }
        OBJECT => match result.get("results") {
            Some(Json::Array(items)) => items.len(),
            _ => usize::from(result.get("full_name").is_some()),
        },
        _ => match result.get("shown") {
            Some(Json::Int(value)) => usize::try_from(*value).unwrap_or(0),
            _ => 0,
        },
    }
}

/// Говорит ли поле, что ответ неполон.
fn marks_incomplete(key: &str, value: &Json) -> bool {
    if key == "error" {
        return !value.is_null();
    }
    match value {
        Json::Bool(true) => {
            key == "truncated"
                || key.ends_with("_truncated")
                || key.ends_with("_omitted")
                || key.ends_with("_shortened")
        }
        Json::Bool(false) => key == "complete",
        Json::Int(value) => key == "files_unreadable" && *value > 0,
        Json::String(text) => key == "status" && text != "ok" && text != "ready",
        _ => false,
    }
}

/// Неполон ли ответ одного репозитория.
fn is_partial(payload: &Json) -> bool {
    is_incomplete(payload, INCOMPLETE_DEPTH)
}

fn is_incomplete(value: &Json, depth: usize) -> bool {
    if depth == 0 {
        return false;
    }
    match value {
        Json::Object(fields) => {
            for (key, value) in fields {
                if marks_incomplete(key.as_str(), value) || is_incomplete(value, depth - 1) {
                    return true;
                }
            }
            false
        }
        Json::Array(items) => {
            for item in items {
                if is_incomplete(item, depth - 1) {
                    return true;
                }
            }
            false
        }
        _ => false,
    }
}

/// Ошибка ли это или отказ вместо данных.
fn is_error(payload: &Json) -> bool {
    if payload.get("error").is_some() {
        return true;
    }
    if let Some(result) = payload.get("result") {
        if result.get("error").is_some() {
            return true;
        }
    }
    match payload.get("status") {
        Some(Json::String(status)) => status != "ok" && status != "ready",
        _ => false,
    }
}

/// Помечает, что объекты спрашивает набор: одиночный вызов `limit` не слушается, а
/// набор ограничивает им и список, и поиск по имени.
pub(crate) fn mark_set(tool: &str, args: &mut Json) {
    if tool != OBJECT {
        return;
    }
    if let Json::Object(fields) = args {
        let mut own = Vec::new();
        for (key, value) in fields.iter() {
            if key == "repo" {
                own.push(value.clone());
            }
        }
        set(fields, "repos", Json::Array(own));
    }
}

/// Аргументы для одного репозитория набора.
fn args_for(args: &Json, alias: &str, limit: usize) -> Json {
    let mut out = Vec::new();
    if let Json::Object(fields) = args {
        for (key, value) in fields {
            if key != "repos" {
                set(&mut out, key.as_str(), value.clone());
            }
        }
    }
    set(&mut out, "repo", Json::text(alias));
    set(&mut out, "limit", count(limit));
    Json::Object(out)
}

/// Ответ одного репозитория: ошибка аргументов — тоже ответ.
pub(crate) fn payload_of(
    source: &Source,
    tool: &str,
    args: &Json,
    scope: &mut Scope,
    limits: &Limits,
) -> Json {
    let mut value = match Args::parse(tool, args) {
        Ok(args) => search_one(source, tool, &args, scope, limits),
        Err(message) => return object(vec![("error", Json::String(message))]),
    };
    value.sort_keys();
    value
}

/// Снимает с ответа `_meta` и говорит, сколько байтов оно занимало. Клиент его не
/// видит, но оригинал снимает его уже после дележа предела.
pub(crate) fn take_meta(payload: &mut Json) -> usize {
    let mut size = 0;
    if let Json::Object(fields) = payload {
        for (key, value) in fields.iter() {
            if key == "_meta" {
                // `"_meta":` и запятая после него.
                size = value.to_text().len() + 9;
            }
        }
        fields.retain(|field| field.0 != "_meta");
    }
    size
}

/// Сколько байтов заняло бы в ответе поле `_meta`: перечень файлов, от которых он
/// зависит, и время их изменения. Оригинал снимает его уже после дележа предела.
fn meta_size(index: &Index, payload: &Json, files: &mut Vec<usize>) -> usize {
    if payload.get("result").is_none() {
        return 0;
    }
    files.sort();
    files.dedup();
    let mut paths = Vec::new();
    let mut times = Vec::new();
    for at in files.iter() {
        if let Some(entry) = index.files.get(*at) {
            paths.push(Json::text(entry.path.as_str()));
            times.push((entry.path.clone(), Json::Int(entry.mtime)));
        }
    }
    let meta = object(vec![
        ("dependent_files", Json::Array(paths)),
        ("file_mtimes", Json::Object(times)),
    ]);
    // `"_meta":` и запятая после него.
    meta.to_text().len() + 9
}

/// Поиск по набору репозиториев. Репозитории просматриваются по очереди: `next` говорит,
/// чем искать в следующем, а ответ возвращают `here`, `there` или `add`.
pub struct Search {
    tool: String,
    args: Json,
    limits: Limits,
    /// Предел всего ответа в байтах.
    bytes: usize,
    limit: usize,
    /// Сколько байтов ответа досталось репозиторию, до которого дошла очередь.
    left_bytes: usize,
    scope: Scope,
    groups: Vec<Json>,
    shown: usize,
    hidden: usize,
    is_complete: bool,
}

impl Search {
    /// Ошибка — отказ всего вызова.
    pub fn new(tool: &str, args: &Json, limits: &Limits) -> Result<Search, String> {
        let bytes = response_bytes(args, limits)?;
        let limit = total_limit(tool, args)?;
        Ok(Search {
            tool: tool.to_string(),
            args: args.clone(),
            limits: limits.clone(),
            bytes,
            limit,
            left_bytes: 0,
            scope: Scope::multi(limit),
            groups: Vec::new(),
            shown: 0,
            hidden: 0,
            is_complete: true,
        })
    }

    /// Аргументы для очередного репозитория. `None` — пределы исчерпаны, он пропущен.
    pub fn next(&mut self, alias: &str) -> Option<Json> {
        let used = Json::Array(self.groups.clone()).to_text().len() + self.hidden;
        self.left_bytes = (self.bytes.saturating_sub(RESERVE_BYTES) / 3)
            .saturating_sub(used)
            .saturating_sub(RESERVE_BYTES);
        let left = self.scope.remaining(self.scope.budget);
        let reason = if self.shown >= self.limit {
            "limit"
        } else if self.left_bytes < GROUP_MIN_BYTES {
            "response_bytes"
        } else if left.files == 0 || left.compressed == 0 || left.bytes == 0 {
            "scan_budget"
        } else {
            let remaining = self.limit - self.shown;
            self.scope.limit = Some(remaining);
            self.scope.response_bytes = self.left_bytes / 2;
            let mut args = args_for(&self.args, alias, remaining);
            if let Json::Object(fields) = &mut args {
                set(fields, "max_response_bytes", count(self.left_bytes));
            }
            mark_set(self.tool.as_str(), &mut args);
            return Some(args);
        };
        self.skip(alias, reason);
        None
    }

    /// Репозиторий не просматривался.
    pub fn skip(&mut self, alias: &str, reason: &str) {
        self.groups.push(object(vec![
            ("repo", Json::text(alias)),
            ("status", Json::text("skipped")),
            ("reason", Json::text(reason)),
        ]));
        self.is_complete = false;
    }

    /// Такого репозитория больше нет.
    pub fn miss(&mut self, alias: &str) {
        self.groups.push(object(vec![
            ("repo", Json::text(alias)),
            ("status", Json::text("error")),
            ("error", Json::text("unknown repo")),
        ]));
        self.is_complete = false;
    }

    /// Ищет в репозитории этой машины. `args` дал `next`.
    pub fn here(&mut self, source: &Source, args: &Json) {
        let limits = self.limits.clone();
        let tool = self.tool.as_str();
        let payload = payload_of(source, tool, args, &mut self.scope, &limits);
        self.hidden += meta_size(source.index, &payload, &mut self.scope.dependent);
        self.scope.dependent.clear();
        self.add(source.alias, payload);
    }

    /// Запрос к другой машине с остатками общих пределов.
    pub fn request(&self, mut args: Json, time_ms: u64) -> Request {
        // Запрос с `repos` другая машина отклонит, пометку она ставит сама.
        if let Json::Object(fields) = &mut args {
            fields.retain(|field| field.0 != "repos");
        }
        Request {
            tool: self.tool.clone(),
            args,
            budget: self.scope.remaining(Budget::multi_repo()),
            header_budget: self.scope.remaining_headers(),
            limit: self.limit - self.shown,
            response_bytes: self.left_bytes,
            time_ms: time_ms.min(MAX_TIME_MS),
        }
    }

    /// Ответ другой машины; `forwarded` — с чем её спрашивали.
    pub fn there(&mut self, alias: &str, forwarded: &Forwarded, response: Response) {
        self.scope.usage.add(&response.usage);
        // У шапок оригинал складывает только эти три числа.
        self.scope.header_usage.add(&Usage {
            files: response.header_usage.files,
            compressed: response.header_usage.compressed,
            bytes: response.header_usage.bytes,
            ..Usage::default()
        });
        let mut payload = response.payload;
        forwarded.explain(&mut payload);
        payload.sort_keys();
        self.add(alias, payload);
    }

    /// Другая машина оборвала ответ: сколько она израсходовала, неизвестно, и остальные
    /// репозитории не просматриваются.
    pub fn lose_count(&mut self) {
        self.scope.usage.stopped = Some(Stop::RemoteUsageUnknown);
    }

    /// Готовый ответ репозитория: данные или отказ вместо них.
    pub fn add(&mut self, alias: &str, mut payload: Json) {
        self.hidden += take_meta(&mut payload);
        self.shown += shown_in(self.tool.as_str(), &payload);
        let is_partial = is_partial(&payload);
        self.is_complete = self.is_complete && !is_partial;
        let status = if is_error(&payload) {
            "error"
        } else if is_partial {
            "partial"
        } else {
            "ok"
        };
        self.groups.push(object(vec![
            ("repo", Json::text(alias)),
            ("status", Json::text(status)),
            ("payload", payload),
        ]));
    }

    /// Ответ набора, ужатый до своего предела. Ошибка — отказ всего вызова.
    pub fn finish(self) -> Result<Json, String> {
        let result = object(vec![
            ("repos", Json::Array(self.groups)),
            ("shown", count(self.shown)),
            ("limit", count(self.limit)),
            ("truncated", Json::Bool(!self.is_complete)),
            ("complete", Json::Bool(self.is_complete)),
            ("header_usage", self.scope.header_usage.to_json()),
            ("search_usage", self.scope.usage.to_json()),
        ]);
        let mut value = object(vec![("result", result)]);
        value.sort_keys();
        fit(&mut value, self.tool.as_str(), &self.args, self.bytes)?;
        value.sort_keys();
        Ok(value)
    }
}

/// Размер ответа `tools/call` с этими данными: они в нём дважды, текстом и объектом.
fn delivered_size(value: &Json) -> usize {
    let text = value.to_text();
    let size = text.len();
    let block = object(vec![
        ("type", Json::text("text")),
        ("text", Json::String(text)),
    ]);
    let shell = object(vec![
        ("content", Json::Array(vec![block])),
        ("isError", Json::Bool(false)),
    ]);
    // `,"structuredContent":`
    shell.to_text().len() + 21 + size
}

/// Ужимает ответ набора до `bytes` байт: с конца убирает находки репозиториев,
/// оставляя их предупреждения. Замечания о ключах должны быть дописаны раньше. `args` —
/// аргументы вызова: по ним срезанный репозиторий получает вызов, который начинает сначала.
pub fn fit(value: &mut Json, tool: &str, args: &Json, bytes: usize) -> Result<(), String> {
    recount(value, tool);
    while delivered_size(value) > bytes {
        // Первым уступает пояснение об индексе прежней версии: оно одинаково у всех
        // репозиториев и длиннее самих строк.
        if shorten_stale_notices(value) {
            continue;
        }
        // Продолжения уступают место данным: без них ответ такой же, как до страниц.
        let mut bare = value.clone();
        drop_continuations(&mut bare);
        if delivered_size(&bare) <= bytes {
            *value = bare;
            return Ok(());
        }
        if !trim_last(value, tool, args) {
            return Err("max_response_bytes: превышен бюджет диагностики неизвестных параметров или других обязательных предупреждений и групп; увеличьте бюджет".to_string());
        }
        recount(value, tool);
        value.sort_keys();
    }
    Ok(())
}

fn result_of(value: &mut Json) -> Option<&mut Vec<(String, Json)>> {
    if let Json::Object(fields) = value {
        for field in fields.iter_mut() {
            if field.0 == "result" {
                return match &mut field.1 {
                    Json::Object(result) => Some(result),
                    _ => None,
                };
            }
        }
    }
    None
}

fn groups_of(value: &mut Json) -> Option<&mut Vec<Json>> {
    for field in result_of(value)?.iter_mut() {
        if field.0 == "repos" {
            return match &mut field.1 {
                Json::Array(groups) => Some(groups),
                _ => None,
            };
        }
    }
    None
}

fn recount(value: &mut Json, tool: &str) {
    let mut shown = 0;
    if let Some(groups) = groups_of(value) {
        for group in groups.iter() {
            if let Some(payload) = group.get("payload") {
                shown += shown_in(tool, payload);
            }
        }
    }
    if let Some(result) = result_of(value) {
        set(result, "shown", count(shown));
    }
}

/// Оставляет от пояснений об индексе прежней версии отметку `data_version_stale` и номера
/// версий. `true` — было что сокращать.
fn shorten_stale_notices(value: &mut Json) -> bool {
    let mut is_shortened = false;
    let Some(groups) = groups_of(value) else {
        return false;
    };
    for group in groups.iter_mut() {
        for place in ["payload", "warnings"] {
            let Some(Json::Object(payload)) = get_mut(group, place) else {
                continue;
            };
            let is_stale = payload
                .iter()
                .any(|field| field.0 == "data_version_stale" && field.1 == Json::Bool(true));
            if !is_stale {
                continue;
            }
            is_shortened |= take(payload, "data_version_hint").is_some();
            for (key, value) in payload.iter_mut() {
                if let Json::Object(fields) = value {
                    if key == "data_version" {
                        is_shortened |= take(fields, "message").is_some();
                        is_shortened |= take(fields, "command").is_some();
                    } else if key == "result" {
                        is_shortened |= take(fields, "stale_index").is_some();
                    }
                }
            }
        }
    }
    is_shortened
}

/// Убирает вызовы продолжения и блоки страниц у всех репозиториев набора.
fn drop_continuations(value: &mut Json) {
    let Some(groups) = groups_of(value) else {
        return;
    };
    for group in groups.iter_mut() {
        if let Json::Object(fields) = group {
            take(fields, "next_call");
        }
        let Some(payload) = get_mut(group, "payload") else {
            continue;
        };
        if let Json::Object(fields) = payload {
            take(fields, "page");
        }
        if let Some(Json::Object(fields)) = get_mut(payload, "result") {
            take(fields, "page");
        }
    }
}

/// Поля ответа, которые остаются и без находок.
fn is_kept(key: &str) -> bool {
    const KEPT: [&str; 11] = [
        "error",
        "files_unreadable",
        "search_usage",
        "header_usage",
        "complete",
        "truncated",
        "other_category",
        "unknown_params",
        "unknown_params_note",
        "stale_index",
        "data_version",
    ];
    KEPT.contains(&key)
        || key.contains("hint")
        || key.contains("warning")
        || key.contains("reason")
        || key.contains("incomplete")
        || key.starts_with("file_annotations")
}

/// Длинные пометки о файлах срезанных строк уходят вместе со строками: у частого имени они
/// занимали весь ответ набора и вытесняли `next_call`.
fn drop_long_annotations(fields: &mut Vec<(String, Json)>) {
    fields.retain(|field| {
        field.0 != "file_annotations" || field.1.to_text().len() <= TRIMMED_ANNOTATIONS_BYTES
    });
}

/// Ответ репозитория без находок: предупреждения и отметка о сокращении.
fn without_hits(payload: Json, omitted: usize) -> Json {
    let fields = match payload {
        Json::Object(fields) => fields,
        other => return other,
    };
    let mut summary: Vec<(String, Json)> = Vec::new();
    let mut out = Vec::new();
    for (key, value) in fields {
        // Страница срезана вместе с находками.
        if key == "page" {
            continue;
        }
        if key != "result" {
            out.push((key, value));
            continue;
        }
        if let Json::Object(result) = value {
            for (key, value) in result {
                if is_kept(key.as_str()) {
                    let key = if key == "reason" {
                        "search_reason"
                    } else {
                        key.as_str()
                    };
                    set(&mut summary, key, value);
                }
            }
        }
    }
    drop_long_annotations(&mut out);
    drop_long_annotations(&mut summary);
    set(&mut summary, "omitted", Json::Bool(true));
    set(&mut summary, "reason", Json::text("response_bytes"));
    set(&mut summary, "shown_before_cap", count(omitted));
    set(&mut summary, "complete", Json::Bool(false));
    set(&mut summary, "truncated", Json::Bool(true));
    set(&mut out, "result", Json::Object(summary));
    Json::Object(out)
}

/// Убирает находки последнего репозитория, у которого они ещё есть.
fn trim_last(value: &mut Json, tool: &str, args: &Json) -> bool {
    let groups = match groups_of(value) {
        Some(groups) => groups,
        None => return false,
    };
    let mut last = groups.len();
    let mut found = false;
    while last > 0 && !found {
        last -= 1;
        found = groups[last].get("payload").is_some();
    }
    if !found {
        return false;
    }
    if let Json::Object(fields) = &mut groups[last] {
        let mut kept: Vec<(String, Json)> = Vec::new();
        for (key, value) in fields.drain(..) {
            if key == "payload" {
                let omitted = shown_in(tool, &value);
                set(&mut kept, "warnings", without_hits(value, omitted));
            } else {
                kept.push((key, value));
            }
        }
        set(&mut kept, "status", Json::text("truncated"));
        set(&mut kept, "reason", Json::text("response_bytes"));
        restart_group(&mut kept, tool, args);
        *fields = kept;
    }
    if let Some(result) = result_of(value) {
        set(result, "complete", Json::Bool(false));
        set(result, "truncated", Json::Bool(true));
    }
    true
}
