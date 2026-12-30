//! Обработчики событий форм (`xml/forms.rs`, `parse_mdo_form_handlers` и
//! `index_extras/edt_forms.rs`).

use crate::events::form_event_to_russian;
use crate::nfc::nfc;
use crate::paths;
use crate::scan::Scan;
use crate::tags;
use ci_base::form_bin::{form_layout, is_form_bin};
use ci_bsl_base::{BslData, MetadataForm};
use ci_bsl_meta::externals::{External, discover, is_config_form_dir, is_unpacked_area};
use ci_json::Json;
use ci_xml::{Event, Reader};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct FormHandler {
    /// Русское имя события или имя команды формы.
    pub event: String,
    /// Процедура модуля формы.
    pub handler: String,
    /// Элемент-владелец; `None` — событие самой формы.
    pub element: Option<String>,
    /// Команда формы (`<Command>`) или кнопка панели обычной формы, а не событие.
    pub is_command: bool,
}

/// Сообщение с номером строки, на которой стоит место `position`.
fn form_error(content: &str, position: usize, message: &str) -> String {
    let mut line = 1usize;
    let mut at = 0usize;
    for byte in content.as_bytes() {
        if at >= position {
            break;
        }
        if *byte == b'\n' {
            line += 1;
        }
        at += 1;
    }
    format!("Form XML, строка {line}: {message}")
}

struct FormParser {
    handlers: Vec<FormHandler>,
    event: Option<String>,
    command: Option<String>,
    tags: Vec<String>,
    /// По имени элемента на каждый открытый тег: владелец обработчика —
    /// ближайший именованный предок.
    owners: Vec<Option<String>>,
    text: String,
}

impl FormParser {
    fn start(&mut self, local: &str, name: Option<String>) {
        match local {
            "Event" => {
                self.event = name;
                self.owners.push(None);
            }
            "Command" => {
                self.command = name;
                self.owners.push(None);
            }
            _ => {
                let owner = match name {
                    Some(name) if !name.is_empty() => Some(name),
                    _ => None,
                };
                self.owners.push(owner);
            }
        }
        self.tags.push(local.to_string());
    }

    fn takes_text(&self) -> bool {
        match self.tags.last() {
            Some(tag) => tag.as_str() == "Event" || tag.as_str() == "Action",
            None => false,
        }
    }

    fn owner(&self) -> Option<String> {
        let mut at = self.owners.len();
        while at > 0 {
            at -= 1;
            if let Some(name) = &self.owners[at] {
                return Some(name.clone());
            }
        }
        None
    }

    fn end(&mut self, local: &str) {
        let handler = tags::trimmed(self.text.as_str());
        self.text.clear();
        if local == "Event" {
            if let Some(event) = self.event.take() {
                if !handler.is_empty() && !event.is_empty() {
                    self.handlers.push(FormHandler {
                        event: form_event_to_russian(event.as_str()).to_string(),
                        handler,
                        element: self.owner(),
                        is_command: false,
                    });
                }
            }
        } else if local == "Action" {
            if let Some(command) = &self.command {
                if !handler.is_empty() && !command.is_empty() {
                    self.handlers.push(FormHandler {
                        event: command.clone(),
                        handler,
                        element: None,
                        is_command: true,
                    });
                }
            }
        }
        if local == "Command" {
            self.command = None;
        }
        self.tags.pop();
        self.owners.pop();
    }
}

/// Последний атрибут `name`. Повторы не отсеиваются, как в оригинале.
fn name_attribute(reader: &Reader) -> Option<String> {
    let mut found: Option<String> = None;
    for attribute in reader.attributes_unchecked() {
        if tags::first_local(attribute.name.as_str()) == "name" {
            found = Some(attribute.value);
        }
    }
    found
}

/// Обработчики `Form.xml`. Ошибка — текст с номером строки: обработчики
/// испорченного файла не берутся вовсе.
pub fn parse_form_xml(content: &str) -> Result<Vec<FormHandler>, String> {
    let mut reader = Reader::new(content);
    let mut parser = FormParser {
        handlers: Vec::new(),
        event: None,
        command: None,
        tags: Vec::new(),
        owners: Vec::new(),
        text: String::new(),
    };
    loop {
        let position = reader.offset();
        let event = match reader.next() {
            Ok(event) => event,
            Err(error) => {
                return Err(form_error(
                    reader.source(),
                    error.offset,
                    error.message.as_str(),
                ));
            }
        };
        match event {
            Event::Start { name, .. } => {
                if name.as_str().starts_with('<') {
                    return Err(form_error(
                        reader.source(),
                        position,
                        "invalid XML tag name",
                    ));
                }
                let local = tags::first_local(name.as_str());
                if local == "BaseForm" {
                    // Копия формы основной конфигурации внутри расширения.
                    if let Err(error) = reader.read_to_end(name.as_str()) {
                        let message = error.message.as_str();
                        return Err(form_error(reader.source(), error.offset, message));
                    }
                    continue;
                }
                let owner = name_attribute(&reader);
                parser.start(local, owner);
            }
            Event::Empty { name, .. } => {
                if name.as_str().starts_with('<') {
                    return Err(form_error(
                        reader.source(),
                        position,
                        "invalid XML tag name",
                    ));
                }
                parser.event = None;
                parser.text.clear();
            }
            Event::End { name } => parser.end(tags::first_local(name.as_str())),
            Event::Text(part) => {
                if parser.takes_text() {
                    parser.text.push_str(part.as_str());
                }
            }
            Event::Eof => {
                if let Some(tag) = parser.tags.last() {
                    let message = format!("missing closing tag for <{tag}>");
                    return Err(form_error(
                        reader.source(),
                        reader.offset(),
                        message.as_str(),
                    ));
                }
                return Ok(parser.handlers);
            }
            _ => {}
        }
    }
}

/// Тип, под которым обычная форма хранит обработчик события.
const ORDINARY_HANDLER: &str = "e1692cc2-605b-4535-84dd-28440238746c";

/// События самой обычной формы по коду. Соответствие сверено автором оригинала по выгрузке,
/// где процедуры названы именами событий.
fn ordinary_form_event(code: &str) -> Option<&'static str> {
    match code {
        "70000" => Some("ПередОткрытием"),
        "70001" => Some("ПриОткрытии"),
        "70002" => Some("ПередЗакрытием"),
        "70003" => Some("ПриЗакрытии"),
        "70004" => Some("ОбработкаВыбора"),
        "70007" => Some("ОбработкаОповещения"),
        "70009" => Some("ОбновлениеОтображения"),
        "80000" => Some("ПередЗаписью"),
        "80001" => Some("ПриЗаписи"),
        "80002" => Some("ПослеЗаписи"),
        _ => None,
    }
}

fn is_number(text: &str) -> bool {
    let mut is_digits = !text.is_empty();
    for byte in text.bytes() {
        is_digits = is_digits && byte.is_ascii_digit();
    }
    is_digits
}

fn is_identifier(text: &str) -> bool {
    let mut is_word = !text.is_empty();
    for symbol in text.chars() {
        is_word = is_word && (symbol.is_alphanumeric() || symbol == '_');
    }
    is_word
}

/// `6,<идентификатор кнопки>,1` — начало записи о кнопке командной панели.
fn is_panel_button(code: &str) -> bool {
    let mut fields = code.split(',');
    let numbers = (fields.next(), fields.next(), fields.next(), fields.next());
    match numbers {
        (Some(version), Some(id), Some(count), None) => {
            is_number(version) && is_number(count) && id.len() == 36 && id.split('-').count() == 5
        }
        _ => false,
    }
}

/// Обработчики событий обычной формы из её разметки:
/// `{<код события>,<тип>,{3,"<процедура>",…`. Код события элемента зависит от вида элемента,
/// поэтому имя такого события не называется, остаётся код. У кнопки командной панели на месте
/// кода её идентификатор: `{6,<идентификатор>,1,<тип>,{3,"<процедура>",{1,"<действие>",…`.
pub fn parse_ordinary_form(layout: &str) -> Vec<FormHandler> {
    let mut handlers = Vec::new();
    // Кусок между отметками кончается кодом обработчика, следующий начинается с его имени.
    let mut pieces = layout.split(ORDINARY_HANDLER);
    let mut before = pieces.next().unwrap_or("");
    for after in pieces {
        let head = before.trim_end_matches(',');
        before = after;
        let code = match head.rsplit_once('{') {
            Some((_, code)) => code,
            None => continue,
        };
        let mut quoted = after.split('"');
        let handler = quoted.nth(1).unwrap_or("");
        let is_command = is_panel_button(code);
        if !(is_command || is_number(code)) || !is_identifier(handler) {
            continue;
        }
        let event = if is_command {
            match quoted.nth(1) {
                Some(action) if is_identifier(action) => action.to_string(),
                _ => handler.to_string(),
            }
        } else {
            match ordinary_form_event(code) {
                Some(event) => event.to_string(),
                None => format!("событие элемента, код {code}"),
            }
        };
        handlers.push(FormHandler {
            event,
            handler: handler.to_string(),
            element: None,
            is_command,
        });
    }
    handlers
}

/// Обработчики формы Конфигуратора: управляемой из `Form.xml`, обычной из `Form.bin`.
fn parse_form_file(scan: &Scan, path: &str) -> Result<Vec<FormHandler>, String> {
    if is_form_bin(scan.inner(path)) {
        return match form_layout(&scan.read_bytes(path)?) {
            Some(layout) => Ok(parse_ordinary_form(layout.as_str())),
            None => Err("в Form.bin нет разметки обычной формы".to_string()),
        };
    }
    let content = scan.read_text(path)?;
    if content.trim().is_empty() {
        return Err("Form XML: файл пуст".to_string());
    }
    parse_form_xml(content.as_str())
}

/// Владелец, имя формы и обработчики одной строки таблицы.
type Sources = Vec<(String, Vec<FormHandler>)>;

fn handler_json(handler: &FormHandler, source: Option<&str>) -> Json {
    // Порядок ключей — по возрастанию, как печатает `serde_json::Value`.
    let mut fields: Vec<(String, Json)> = Vec::new();
    if let Some(element) = &handler.element {
        fields.push(("element".to_string(), Json::text(element.as_str())));
    }
    fields.push(("event".to_string(), Json::text(handler.event.as_str())));
    fields.push(("handler".to_string(), Json::text(handler.handler.as_str())));
    if handler.is_command {
        fields.push(("kind".to_string(), Json::text("command")));
    }
    if let Some(path) = source {
        fields.push(("source_path".to_string(), Json::text(path)));
    }
    Json::Object(fields)
}

/// Колонки `handlers_json` и `source_paths_json`. У общей формы каждая привязка
/// несёт путь своего описания.
pub fn merge_handlers(mut sources: Sources, scope_single: bool) -> (String, String) {
    sources.sort_by(
        |a: &(String, Vec<FormHandler>), b: &(String, Vec<FormHandler>)| {
            a.0.as_bytes().cmp(b.0.as_bytes())
        },
    );
    let mut scoped = scope_single || sources.len() > 1;
    for (path, _) in &sources {
        // Модуль обычной формы — сам этот файл: путь в привязке ведёт прямо к нему.
        scoped = scoped || is_form_bin(path.as_str());
    }
    let mut handlers: Vec<Json> = Vec::new();
    let mut origins: Vec<Json> = Vec::new();
    for (path, list) in &sources {
        origins.push(Json::text(path.as_str()));
        for handler in list {
            let source = if scoped { Some(path.as_str()) } else { None };
            handlers.push(handler_json(handler, source));
        }
    }
    (
        Json::Array(handlers).to_text(),
        Json::Array(origins).to_text(),
    )
}

/// Ближайшая область, которой принадлежит файл: проверяется диск, как в оригинале.
fn area_dir<'a>(scan: &Scan, inner: &'a str) -> &'a str {
    let mut dir = inner.rsplit_once('/');
    while let Some((folder, _)) = dir {
        let config = paths::join(folder, "Configuration.xml");
        if scan.repo.is_file(config.as_str()) && !is_unpacked_area(&scan.repo, folder) {
            return folder;
        }
        dir = folder.rsplit_once('/');
    }
    ""
}

/// Владелец и имя формы по её папке, если это форма конфигурации.
fn config_form(scan: &Scan, dir: &str) -> Option<(String, String)> {
    if is_config_form_dir(&scan.repo, dir) {
        paths::form_owner(dir)
    } else {
        None
    }
}

/// Владелец и имя формы по пути `Form.xml` от корня репозитория.
pub fn decode_form_path(scan: &Scan, path: &str) -> Option<(String, String)> {
    let inner = scan.inner(path);
    let dir = paths::parent(inner)?;
    let nested = if paths::file_name(dir) == "Ext" {
        match paths::parent(dir) {
            Some(form) => config_form(scan, form),
            None => None,
        }
    } else {
        None
    };
    let flat = config_form(scan, dir);
    let (owner, name) = match (nested, flat) {
        (Some(nested), Some(flat)) => {
            // `Ext` может быть именем формы: решает глубина от корня выгрузки.
            let depth = paths::depth(paths::strip_dir(inner, area_dir(scan, inner))?);
            let expected = if paths::parent_name(dir) == "CommonForms" {
                3
            } else {
                5
            };
            if depth == expected { flat } else { nested }
        }
        (Some(nested), None) => nested,
        (None, Some(flat)) => flat,
        (None, None) => return None,
    };
    Some((nfc(owner.as_str()), nfc(name.as_str())))
}

struct Found {
    valid: Sources,
    errors: Vec<(String, String)>,
}

fn errors_json(mut errors: Vec<(String, String)>) -> Option<String> {
    if errors.is_empty() {
        return None;
    }
    errors.sort_by(|a: &(String, String), b: &(String, String)| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut items: Vec<Json> = Vec::new();
    for (path, message) in errors {
        items.push(Json::Object(vec![
            ("path".to_string(), Json::String(path)),
            ("message".to_string(), Json::String(message)),
        ]));
    }
    Some(Json::Array(items).to_text())
}

/// Форма внешней обработки: `<объект>/Forms/<Форма>/[Ext/]Form.xml`.
fn external_form(externals: &[External], inner: &str) -> Option<(String, String)> {
    let mut form = paths::parent(inner)?;
    if paths::file_name(form) == "Ext" {
        form = paths::parent(form)?;
    }
    let container = paths::parent(form)?;
    if paths::file_name(container) != "Forms" {
        return None;
    }
    let object = paths::parent(container)?;
    for item in externals {
        if item.dir == object {
            return Some((item.owner_key(), nfc(paths::file_name(form))));
        }
    }
    None
}

fn form_key(scan: &Scan, externals: &[External], path: &str) -> Option<(String, String)> {
    match external_form(externals, scan.inner(path)) {
        Some(key) => Some(key),
        None => decode_form_path(scan, path),
    }
}

/// Формы выгрузки Конфигуратора и внешних обработок, по возрастанию владельца и имени.
pub fn collect(scan: &Scan, data: &mut BslData) {
    let externals = discover(&scan.repo, &scan.loose);
    let mut forms: BTreeMap<(String, String), Found> = BTreeMap::new();
    for path in &scan.forms {
        let key = match form_key(scan, &externals, path.as_str()) {
            Some(key) => key,
            None => continue,
        };
        let source = paths::relative(scan.root.as_str(), path.as_str());
        let parsed = parse_form_file(scan, path.as_str());
        let mut found = match forms.remove(&key) {
            Some(found) => found,
            None => Found {
                valid: Vec::new(),
                errors: Vec::new(),
            },
        };
        match parsed {
            Ok(handlers) => found.valid.push((source, handlers)),
            Err(message) => found.errors.push((source, message)),
        }
        forms.insert(key, found);
    }
    for ((owner_full_name, form_name), found) in forms {
        let (handlers, origins) = merge_handlers(found.valid, !found.errors.is_empty());
        data.forms.push(MetadataForm {
            owner_full_name,
            form_name,
            handlers_json: Some(handlers),
            source_paths_json: origins,
            parse_errors_json: errors_json(found.errors),
        });
    }
}

/// Формы проектов EDT. `primary` — корень основного проекта.
pub fn collect_edt(primary: &str, scan: &Scan, data: &mut BslData) {
    let mut forms: BTreeMap<(String, String), (Sources, bool)> = BTreeMap::new();
    let mut errors: BTreeMap<(String, String), Vec<(String, String)>> = BTreeMap::new();
    for path in &scan.edt_forms {
        let (key, object, src) = match edt_location(path.as_str()) {
            Some(found) => found,
            None => continue,
        };
        let mut known = false;
        for root in &scan.edt_roots {
            if root.as_str() == src {
                known = true;
            }
        }
        let mdo = paths::join(object, format!("{}.mdo", paths::file_name(object)).as_str());
        if !known || !scan.is_file(mdo.as_str()) {
            continue;
        }
        let source = paths::relative(scan.root.as_str(), path.as_str());
        let content = match scan.read_text(path.as_str()) {
            Ok(content) => content,
            Err(_) => continue,
        };
        // Обработчики до повреждения остаются, но их может быть меньше, чем в форме.
        if let Some(reason) = ci_xml::damage(content.as_str()) {
            let error = (source.clone(), format!("Form.form: {reason}"));
            errors.entry(key.clone()).or_default().push(error);
        }
        let mut found = forms.remove(&key).unwrap_or_default();
        found
            .0
            .push((source, crate::edt::parse_form_handlers(content.as_str())));
        if src != primary {
            found.1 = true;
        }
        forms.insert(key, found);
    }
    for ((owner_full_name, form_name), (sources, scope_single)) in forms {
        let (handlers, origins) = merge_handlers(sources, scope_single);
        let key = (owner_full_name, form_name);
        let found = errors.remove(&key).unwrap_or_default();
        let (owner_full_name, form_name) = key;
        data.forms.push(MetadataForm {
            owner_full_name,
            form_name,
            handlers_json: Some(handlers),
            source_paths_json: origins,
            parse_errors_json: errors_json(found),
        });
    }
}

/// Ключ формы, папка объекта и корень проекта по пути `Form.form`.
fn edt_location(path: &str) -> Option<((String, String), &str, &str)> {
    let dir = paths::parent(path)?;
    let (owner, name) = paths::form_owner(dir)?;
    let key = (nfc(owner.as_str()), nfc(name.as_str()));
    let object = if paths::parent_name(dir) == "CommonForms" {
        dir
    } else {
        paths::parent(paths::parent(dir)?)?
    };
    let src = paths::parent(paths::parent(object)?)?;
    Some((key, object, src))
}
