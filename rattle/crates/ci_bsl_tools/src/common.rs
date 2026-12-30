//! Общее для инструментов 1С: поиск объекта по имени, области выгрузки,
//! свежесть описаний, исходные имена событий форм.

use crate::BslRepo;
use crate::form_xml::{FormEvent, form_events};
use crate::json::{array_of, bool_of, get_mut, object, remove, set, str_of, text, texts};
use crate::names::{
    LikePattern, by_bytes, english_kind, name_key, nfc, plural_folder, take_chars,
    with_english_kinds,
};
use ci_base::info::FileInfo;
use ci_bsl_base::{MetadataObject, MetadataParseIssue};
use ci_bsl_parts::events::form_event_to_russian;
use ci_bsl_store::Tables;
use ci_json::Json;
use std::cmp::Ordering;
use std::sync::Arc;

pub const HINT_EMPTY_INDEX: &str = "В индексе этого репозитория 0 файлов.";

pub fn empty_index_hint(repo: &BslRepo) -> Option<&'static str> {
    if repo.index.files.is_empty() {
        Some(HINT_EMPTY_INDEX)
    } else {
        None
    }
}

pub const HINT_BROKEN_LIST: &str = "Перечень объектов неполон: Configuration.xml повреждён, объект может быть в конфигурации. Причина: bsl_sql, SELECT path, message FROM metadata_parse_issues.";

/// Почему объекта может не быть в перечне: индекс пуст или перечень прочитан не целиком.
pub fn object_list_hint(repo: &BslRepo) -> Option<&'static str> {
    for issue in repo.data.parse_issues().iter() {
        if issue.layer == ISSUE_CONFIGURATION {
            return Some(HINT_BROKEN_LIST);
        }
    }
    empty_index_hint(repo)
}

/// Непустая строка параметра `key`.
pub fn object_value<'a>(args: &'a Json, key: &str) -> Option<&'a str> {
    let text = str_of(args, key)?;
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

// ── Перечень объектов ─────────────────────────────────────────────────────

/// Запись перечня с точно таким полным именем.
pub fn object_row<'a>(data: &'a Tables, full_name: &str) -> Option<&'a MetadataObject> {
    for row in data.objects() {
        if row.full_name == full_name {
            return Some(row);
        }
    }
    None
}

/// Почему объект подошёл под критерий.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MatchedBy {
    pub name: bool,
    pub synonym: bool,
    pub languages: Vec<String>,
}

impl MatchedBy {
    pub fn tokens(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.name {
            out.push("name".to_string());
        }
        if self.synonym {
            out.push("synonym".to_string());
        }
        for language in &self.languages {
            out.push(format!("synonym:{language}"));
        }
        out
    }

    fn is_empty(&self) -> bool {
        !self.name && !self.synonym && self.languages.is_empty()
    }
}

/// Подписи синонима по языкам; повреждённая колонка — как пустая.
fn labels_of(row: &MetadataObject) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let source = match &row.synonyms_json {
        Some(source) => source.as_str(),
        None => return out,
    };
    if let Some(Json::Object(fields)) = crate::json::parse(source) {
        for (language, label) in fields {
            match label {
                Json::String(label) => out.push((language, label)),
                _ => return Vec::new(),
            }
        }
    }
    out
}

fn matched_by(row: &MetadataObject, pattern: &mut LikePattern) -> MatchedBy {
    let synonym = match &row.synonym {
        Some(synonym) => synonym.as_str(),
        None => "",
    };
    let mut out = MatchedBy {
        name: pattern.is_match(row.name.as_str()),
        synonym: !synonym.is_empty() && pattern.is_match(synonym),
        languages: Vec::new(),
    };
    for (language, label) in labels_of(row) {
        let same = row.synonym.is_some() && label == synonym;
        if !label.is_empty() && !same && pattern.is_match(label.as_str()) {
            out.languages.push(language);
        }
    }
    out
}

/// Номера строк перечня по возрастанию полного имени.
pub fn objects_by_full_name(data: &Tables) -> Vec<usize> {
    let mut order: Vec<usize> = Vec::with_capacity(data.objects().len());
    let mut at = 0;
    while at < data.objects().len() {
        order.push(at);
        at += 1;
    }
    order.sort_by(|a, b| {
        by_bytes(
            data.objects()[*a].full_name.as_str(),
            data.objects()[*b].full_name.as_str(),
        )
    });
    order
}

/// Объекты по `name_like` и виду после `skip` первых, не больше `cap`, и признак «есть ещё».
pub fn expand_criterion(
    data: &Tables,
    name_like: &str,
    meta_type: Option<&str>,
    skip: usize,
    cap: usize,
) -> (Vec<(String, MatchedBy)>, bool) {
    let wanted = match meta_type {
        Some(kind) => match english_kind(kind) {
            Some(known) => Some(known.to_string()),
            None => Some(kind.to_string()),
        },
        None => None,
    };
    let mut skip = skip;
    let mut out = Vec::new();
    let mut pattern = match LikePattern::new(name_like) {
        Some(pattern) => pattern,
        None => return (out, false),
    };
    for at in objects_by_full_name(data) {
        let row = &data.objects()[at];
        if let Some(kind) = &wanted {
            if row.meta_type != *kind {
                continue;
            }
        }
        let matched = matched_by(row, &mut pattern);
        if matched.is_empty() {
            continue;
        }
        if skip > 0 {
            skip -= 1;
            continue;
        }
        if out.len() >= cap {
            return (out, true);
        }
        out.push((row.full_name.clone(), matched));
    }
    (out, false)
}

/// Имя объекта, как оно записано в конфигурации. Регистр и форма Unicode не важны, вид бывает
/// и русским; имя без вида подходит, если такой объект один.
pub fn resolve_object_name(data: &Tables, input: &str) -> Option<String> {
    if input.is_empty() {
        return None;
    }
    let input = nfc(input);
    if let Some(name) = written_name(data, input.as_str()) {
        return Some(name);
    }
    if input.contains('.') {
        // Имя объекта, похожее на вид, сюда не доходит: оно уже нашлось как записано.
        return written_name(data, with_english_kinds(input.as_str())?.as_str());
    }
    let mut named = objects_named(data, input.as_str());
    if named.len() == 1 { named.pop() } else { None }
}

/// Запись перечня с этим полным именем без учёта регистра; точная важнее.
fn written_name(data: &Tables, input: &str) -> Option<String> {
    if object_row(data, input).is_some() {
        return Some(input.to_string());
    }
    let key = input.to_lowercase();
    let mut found: Option<&str> = None;
    for row in data.objects() {
        if ci_bsl_base::key(row.full_name.as_str()) != key {
            continue;
        }
        let better = match found {
            Some(name) => by_bytes(row.full_name.as_str(), name) == Ordering::Less,
            None => true,
        };
        if better {
            found = Some(row.full_name.as_str());
        }
    }
    match found {
        Some(name) => Some(name.to_string()),
        None => None,
    }
}

/// Объекты любого вида с точно таким именем, кроме макетов; не больше восьми.
pub fn objects_named(data: &Tables, short_name: &str) -> Vec<String> {
    let mut out = Vec::new();
    if short_name.is_empty() {
        return out;
    }
    let tail = format!(".{}", name_key(short_name));
    for row in data.objects() {
        if row.meta_type != "Template"
            && ci_bsl_base::key(row.full_name.as_str()).ends_with(tail.as_str())
        {
            out.push(row.full_name.clone());
        }
    }
    out.sort_by(|a, b| by_bytes(a.as_str(), b.as_str()));
    out.truncate(8);
    out
}

/// Имя для запроса и признак «объект есть в перечне».
pub fn resolve_object(data: &Tables, input: &str) -> (String, bool) {
    match resolve_object_name(data, input) {
        Some(name) => (name, true),
        None => (nfc(input), false),
    }
}

/// Полные имена, чей ключ содержит `part`, по возрастанию имени; не больше восьми.
fn names_with(data: &Tables, kind: Option<&str>, part: &str) -> Vec<String> {
    let mut rows: Vec<&MetadataObject> = Vec::new();
    for row in data.objects() {
        if let Some(kind) = kind {
            if row.meta_type != kind {
                continue;
            }
        }
        if ci_bsl_base::key(row.full_name.as_str()).contains(part) {
            rows.push(row);
        }
    }
    rows.sort_by(|a, b| by_bytes(a.name.as_str(), b.name.as_str()));
    rows.truncate(8);
    let mut out = Vec::new();
    for row in rows {
        out.push(row.full_name.clone());
    }
    out
}

fn add_new(names: &mut Vec<String>, more: Vec<String>) {
    for name in more {
        if !names.contains(&name) {
            names.push(name);
        }
    }
}

/// Похожие имена: то же имя с другим видом, тот же вид с тем же началом имени,
/// затем любое имя с такой подстрокой. Не больше восьми.
pub fn similar_object_names(data: &Tables, full_name: &str) -> Vec<String> {
    let (kind, short) = match full_name.split_once('.') {
        Some((kind, name)) => (Some(english_kind(kind).unwrap_or(kind)), name),
        None => (None, full_name),
    };
    let mut out = objects_named(data, short);
    if let Some(kind) = kind {
        let part = format!(".{}", take_chars(short, 6).to_lowercase());
        add_new(&mut out, names_with(data, Some(kind), part.as_str()));
    }
    if out.len() < 8 {
        let part = take_chars(short, 8).to_lowercase();
        add_new(&mut out, names_with(data, None, part.as_str()));
    }
    out.truncate(8);
    out
}

/// Записать `found`; для неизвестного объекта с пустым ответом — похожие имена и
/// текст подсказки.
pub fn mark_object_found(
    data: &Tables,
    result: &mut Json,
    name: &str,
    found: bool,
    empty: bool,
) -> Option<String> {
    set(result, "found", Json::Bool(found));
    if found || !empty {
        return None;
    }
    let similar = similar_object_names(data, name);
    let advice = if similar.is_empty() {
        "Похожих имён в перечне нет."
    } else {
        "Похожие имена — в did_you_mean."
    };
    set(result, "did_you_mean", texts(&similar));
    if !name.contains('.') {
        if let Some(first) = objects_named(data, name).first() {
            return Some(format!(
                "Имя '{name}' указано без типа, а таких объектов несколько: они первые в \
                 did_you_mean. Повторите запрос с типом, например '{first}'."
            ));
        }
    }
    Some(format!(
        "Объекта '{name}' нет в перечне метаданных индекса, поэтому пустой ответ \
         не означает, что связей нет: проверьте тип и имя. Формат — '<Тип>.<Имя>', \
         например 'Document.X' ('Документ.X' и 'Documents.X' приводятся к нему). {advice}"
    ))
}

/// Предупредить о полях, чьи цели свёрнуты в `*Multiple`.
pub fn warn_collapsed_refs(data: &Tables, result: &mut Json) {
    let mut collapsed = false;
    for link in data.data_links() {
        if link.to_object == "*Multiple" {
            collapsed = true;
            break;
        }
    }
    if !collapsed {
        return;
    }
    set(result, "collapsed_composites_in_repo", Json::Bool(true));
    let warning = "В репозитории есть поля с более чем 30 ссылочными целями. Входящие ссылки могут быть неполными. Проверьте поля через get_data_links(object='*Multiple', direction='in') и их типы через get_object_structure.";
    let hint = match str_of(result, "hint") {
        Some(hint) => format!("{hint}\n{warning}"),
        None => warning.to_string(),
    };
    set(result, "hint", Json::String(hint));
}

// ── Замечания разбора ─────────────────────────────────────────────────────

pub const ISSUE_RIGHTS: &str = "rights";
pub const ISSUE_OBJECT: &str = "object";
/// Перечень объектов области (`Configuration.xml`).
pub const ISSUE_CONFIGURATION: &str = "configuration";

/// Повреждённые файлы слоя `layer`; `owner` — только одного владельца.
pub fn parse_issues<'a>(
    data: &'a Tables,
    layer: &str,
    owner: Option<&str>,
) -> Vec<&'a MetadataParseIssue> {
    let mut out: Vec<&MetadataParseIssue> = Vec::new();
    for issue in data.parse_issues() {
        let owned = match owner {
            Some(owner) => issue.owner == owner,
            None => true,
        };
        if issue.layer == layer && owned {
            out.push(issue);
        }
    }
    out.sort_by(|a, b| match by_bytes(a.owner.as_str(), b.owner.as_str()) {
        Ordering::Equal => by_bytes(a.path.as_str(), b.path.as_str()),
        other => other,
    });
    out
}

// ── Исходные имена событий форм ───────────────────────────────────────────

/// Текст описания из индекса.
pub fn indexed_xml(repo: &BslRepo, path: &str) -> Option<Arc<String>> {
    let at = repo.index.find(path)?;
    if repo.index.files[at].oversize {
        return None;
    }
    Some(repo.index.text(at))
}

fn same_event(row: &Json, item: &FormEvent) -> bool {
    let handler = match str_of(row, "handler") {
        Some(handler) => Some(handler),
        None => str_of(row, "callee"),
    };
    str_of(row, "element") == item.element.as_deref()
        && handler == Some(item.handler.as_str())
        && str_of(row, "event") == Some(form_event_to_russian(item.event.as_str()))
}

/// Дописать `event_xml` — имя события, как оно записано в `Form.xml`. Если в разных
/// файлах оно разное, поле не ставится.
pub fn add_form_events(repo: &BslRepo, handlers: &mut [Json], paths: &[String]) {
    let mut sources: Vec<(&str, Vec<FormEvent>)> = Vec::new();
    for path in paths {
        if !path.ends_with("/Form.xml") {
            continue;
        }
        if let Some(content) = indexed_xml(repo, path.as_str()) {
            if let Some(events) = form_events(content.as_str()) {
                sources.push((path.as_str(), events));
            }
        }
    }
    for row in handlers.iter_mut() {
        if str_of(row, "kind") == Some("command") || str_of(row, "binding") == Some("command") {
            continue;
        }
        if let Some(event) = single_event(row, &sources) {
            set(row, "event_xml", text(event.as_str()));
        }
    }
}

fn single_event(row: &Json, sources: &[(&str, Vec<FormEvent>)]) -> Option<String> {
    let own_path = match str_of(row, "source_path") {
        Some(path) => Some(path),
        None => str_of(row, "path"),
    };
    let mut found: Option<&str> = None;
    for (path, events) in sources {
        if let Some(own) = own_path {
            if own != *path {
                continue;
            }
        }
        for item in events {
            if !same_event(row, item) {
                continue;
            }
            match found {
                Some(first) if first != item.event.as_str() => return None,
                _ => found = Some(item.event.as_str()),
            }
        }
    }
    match found {
        Some(event) => Some(event.to_string()),
        None => None,
    }
}

// ── Области выгрузки ──────────────────────────────────────────────────────

/// `extension_name` области: пусто у корня и у `base`.
pub fn extension_name(area: &str) -> &str {
    if area == "base" { "" } else { area }
}

/// Область лежит в каталоге расширений.
pub fn in_extension_dir(area: &str) -> bool {
    for part in area.split('/') {
        if part.eq_ignore_ascii_case("extensions") || part.eq_ignore_ascii_case("cfe") {
            return true;
        }
    }
    false
}

/// Порядок путей по частям, как у `Path`.
pub fn compare_paths(a: &str, b: &str) -> Ordering {
    let mut left = a.split('/');
    let mut right = b.split('/');
    loop {
        match (left.next(), right.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => match by_bytes(x, y) {
                Ordering::Equal => {}
                other => return other,
            },
        }
    }
}

/// Сначала основа, затем прочие области, затем расширения; внутри — по пути.
pub fn compare_areas(a: &str, b: &str) -> Ordering {
    let left = (in_extension_dir(a), !extension_name(a).is_empty());
    let right = (in_extension_dir(b), !extension_name(b).is_empty());
    match left.cmp(&right) {
        Ordering::Equal => compare_paths(a, b),
        other => other,
    }
}

/// Папки с `Configuration.xml`, в порядке слияния структуры. Корень — пустая строка.
pub fn dump_areas(repo: &BslRepo) -> Vec<String> {
    let mut areas = Vec::new();
    for file in &repo.index.files {
        if file.path == "Configuration.xml" {
            areas.push(String::new());
        } else if let Some(area) = file.path.strip_suffix("/Configuration.xml") {
            areas.push(area.to_string());
        }
    }
    areas.sort_by(|a, b| compare_areas(a.as_str(), b.as_str()));
    areas
}

/// Путь внутри области; `None` — файл не из неё.
fn within<'a>(area: &str, path: &'a str) -> Option<&'a str> {
    if area.is_empty() {
        return Some(path);
    }
    match path.strip_prefix(area) {
        Some(rest) => rest.strip_prefix('/'),
        None => None,
    }
}

/// Описания того же объекта в остальных областях выгрузки.
pub fn other_descriptors(repo: &BslRepo, areas: &[String], primary: &str) -> Vec<String> {
    let mut relative: Option<&str> = None;
    for area in areas {
        if let Some(rest) = within(area.as_str(), primary) {
            let shorter = match relative {
                Some(found) => rest.split('/').count() < found.split('/').count(),
                None => true,
            };
            if shorter {
                relative = Some(rest);
            }
        }
    }
    let mut out = Vec::new();
    let relative = match relative {
        Some(relative) => relative,
        None => return out,
    };
    for area in areas {
        let path = if area.is_empty() {
            relative.to_string()
        } else {
            format!("{area}/{relative}")
        };
        if path != primary && repo.index.file(path.as_str()).is_some() {
            out.push(path);
        }
    }
    out
}

// ── Свежесть описаний ─────────────────────────────────────────────────────

fn number(text: &str, digits: usize) -> Option<u32> {
    if text.len() != digits {
        return None;
    }
    let mut value = 0u32;
    for byte in text.bytes() {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value * 10 + u32::from(byte - b'0');
    }
    Some(value)
}

fn valid_date(date: &str) -> bool {
    let mut parts = date.split('-');
    let (year, month, day) = match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(year), Some(month), Some(day), None) => {
            match (number(year, 4), number(month, 2), number(day, 2)) {
                (Some(year), Some(month), Some(day)) => (year, month, day),
                _ => return false,
            }
        }
        _ => return false,
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let last = match month {
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        1..=12 => 31,
        _ => return false,
    };
    day >= 1 && day <= last
}

fn valid_time(time: &str) -> bool {
    let mut parts = time.split(':');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(hour), Some(minute), Some(second), None) => {
            let whole = match second.split_once('.') {
                Some((whole, _)) => whole,
                None => second,
            };
            match (number(hour, 2), number(minute, 2), number(whole, 2)) {
                (Some(hour), Some(minute), Some(second)) => {
                    hour < 24 && minute < 60 && second <= 60
                }
                _ => false,
            }
        }
        _ => false,
    }
}

fn indexed_at_utc(value: &str) -> String {
    if let Some((date, time)) = value.split_once(' ') {
        if valid_date(date) && valid_time(time) {
            return format!("{date}T{time}Z");
        }
    }
    value.to_string()
}

/// Изменился ли файл на диске после индексации; `None` — сравнить не удалось.
fn is_stale(root: &str, file: &FileInfo) -> Option<bool> {
    let disk = match std::fs::metadata(format!("{root}/{}", file.path)) {
        Ok(disk) => disk,
        Err(error) => {
            return if error.kind() == std::io::ErrorKind::NotFound {
                Some(true)
            } else {
                None
            };
        }
    };
    if !disk.is_file() {
        return Some(true);
    }
    if let Ok(size) = u64::try_from(file.size) {
        if size != disk.len() {
            return Some(true);
        }
    }
    let modified = match disk.modified() {
        Ok(time) => time,
        Err(_) => return None,
    };
    match modified.duration_since(std::time::UNIX_EPOCH) {
        Ok(age) => match i64::try_from(age.as_secs()) {
            Ok(mtime) => Some(mtime != file.mtime),
            Err(_) => None,
        },
        Err(_) => None,
    }
}

/// `indexed_at`, `mtime` и признак `stale` файла из индекса.
pub fn file_freshness(root: &str, file: &FileInfo) -> Json {
    let mut out = object(vec![
        (
            "indexed_at",
            Json::String(indexed_at_utc(file.indexed_at.as_str())),
        ),
        ("mtime", Json::Int(file.mtime)),
    ]);
    if let Some(stale) = is_stale(root, file) {
        set(&mut out, "stale", Json::Bool(stale));
    }
    out
}

/// Где может лежать описание объекта.
fn descriptor_candidates(row: &MetadataObject) -> Vec<String> {
    let folder = match plural_folder(row.meta_type.as_str()) {
        Some(folder) => folder,
        None => return Vec::new(),
    };
    let name = row.name.as_str();
    let chain = match row.full_name.strip_prefix("Subsystem.") {
        Some(chain) if row.meta_type == "Subsystem" && chain.contains(".Subsystem.") => {
            Some(chain.replace(".Subsystem.", "/Subsystems/"))
        }
        _ => None,
    };
    let dir = match chain {
        Some(dir) => dir,
        None => name.to_string(),
    };
    let xml = format!("{folder}/{dir}.xml");
    let mdo = format!("{folder}/{dir}/{name}.mdo");
    if row.sub_config.is_empty() {
        vec![format!("base/{xml}"), xml, format!("src/{mdo}"), mdo]
    } else {
        vec![format!("{}/{xml}", row.sub_config)]
    }
}

/// Дописать объекту `descriptor_freshness`, если его описание нашлось ровно одно.
pub fn add_descriptor_freshness(repo: &BslRepo, target: &mut Json) {
    if repo.index.root.is_empty() {
        return;
    }
    let row = match str_of(target, "full_name") {
        Some(full_name) => match object_row(repo.data, full_name) {
            Some(row) => row,
            None => return,
        },
        None => return,
    };
    let mut only: Option<&FileInfo> = None;
    for path in descriptor_candidates(row) {
        if let Some(file) = repo.index.file(path.as_str()) {
            if only.is_some() {
                return;
            }
            only = Some(file);
        }
    }
    if let Some(file) = only {
        let mut freshness = file_freshness(repo.index.root.as_str(), file);
        set(&mut freshness, "path", text(file.path.as_str()));
        set(target, "descriptor_freshness", freshness);
    }
}

/// Файлы одного объекта ответа: основное описание и копии из расширений. Список
/// копий (`other_paths`) из ответа убирается.
fn take_paths_of(item: &mut Json) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(freshness) = get_mut(item, "descriptor_freshness") {
        if let Some(path) = str_of(freshness, "path") {
            out.push(path.to_string());
        }
        if let Some(Json::Array(others)) = remove(freshness, "other_paths") {
            for other in others {
                if let Json::String(path) = other {
                    out.push(path);
                }
            }
        }
    }
    out
}

/// Файлы-источники каждого объекта ответа.
pub fn take_descriptor_paths(target: &mut Json) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    if let Some(Json::Array(items)) = get_mut(target, "results") {
        for item in items.iter_mut() {
            out.push(take_paths_of(item));
        }
        return out;
    }
    out.push(take_paths_of(target));
    out
}

/// Пути описаний оставшихся в ответе объектов.
pub fn descriptor_paths(target: &Json) -> Vec<String> {
    let mut out = Vec::new();
    let items = match target.get("results") {
        Some(Json::Array(items)) => items.as_slice(),
        _ => std::slice::from_ref(target),
    };
    for item in items {
        if let Some(freshness) = item.get("descriptor_freshness") {
            if let Some(path) = str_of(freshness, "path") {
                out.push(path.to_string());
            }
        }
    }
    out
}

/// Флаг из аргументов; не логическое значение читается как `default`.
pub fn flag(args: &Json, key: &str, default: bool) -> bool {
    match bool_of(args, key) {
        Some(value) => value,
        None => default,
    }
}

/// Строки массива аргумента; прочие значения пропускаются.
pub fn string_items<'a>(args: &'a Json, key: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    for item in array_of(args, key) {
        if let Some(value) = item.as_str() {
            out.push(value);
        }
    }
    out
}

/// Предел ответа из параметра `max_response_bytes`.
pub fn request_budget(args: &Json, limits: &ci_tools::Limits) -> crate::cap::RequestBudget {
    crate::cap::resolve_request_budget(crate::json::usize_of(args, "max_response_bytes"), limits)
}

/// Замечания разбора для ответа: `[{message, path}]` и владелец под ключом `owner_key`.
pub fn parse_issues_json(issues: &[&MetadataParseIssue], owner_key: Option<&str>) -> Json {
    let mut out = Vec::new();
    for issue in issues {
        let mut item = object(vec![
            ("message", text(issue.message.as_str())),
            ("path", text(issue.path.as_str())),
        ]);
        if let Some(key) = owner_key {
            set(&mut item, key, text(issue.owner.as_str()));
        }
        out.push(item);
    }
    Json::Array(out)
}

/// Прочитать JSON из колонки: пустая и повреждённая колонка — `Null`.
pub fn column_json(source: &Option<String>) -> Json {
    match source {
        Some(source) => match crate::json::parse(source.as_str()) {
            Some(value) => value,
            None => Json::Null,
        },
        None => Json::Null,
    }
}
