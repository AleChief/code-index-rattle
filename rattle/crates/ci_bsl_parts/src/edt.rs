//! Выгрузка 1C:EDT: описания `.mdo` и формы `Form.form` (`xml/edt_mdo.rs`).

use crate::events::{event_to_russian, form_event_to_russian};
use crate::forms::FormHandler;
use crate::nfc::nfc;
use crate::paths;
use crate::refs;
use crate::scan::Scan;
use crate::store::Links;
use crate::subscriptions::{self, Subscription};
use crate::tags::trimmed;
use crate::templates::{self, TemplateRow};
use crate::types;
use ci_bsl_base::BslData;
use ci_xml::{Event, Reader, local_name};
use std::collections::HashSet;

fn set_if_filled(slot: &mut Option<String>, value: String) {
    if !value.is_empty() {
        *slot = Some(value);
    }
}

/// Какой текст ждёт разбор формы.
#[derive(Debug, Clone, Copy, PartialEq)]
enum FormText {
    None,
    Event,
    Handler,
    Item,
    Command,
    CommandHandler,
}

struct FormParser {
    handlers: Vec<FormHandler>,
    depth: usize,
    in_handlers: bool,
    event: Option<String>,
    handler: Option<String>,
    in_commands: bool,
    commands_depth: usize,
    in_action: bool,
    command: Option<String>,
    command_handler: Option<String>,
    /// Глубина и имя каждого открытого элемента `<items>`.
    items: Vec<(usize, Option<String>)>,
    wanted: FormText,
    text: String,
}

impl FormParser {
    fn start(&mut self, local: &str) {
        self.depth += 1;
        match local {
            "items" => self.items.push((self.depth, None)),
            "handlers" => {
                self.in_handlers = true;
                self.event = None;
                self.handler = None;
            }
            "formCommands" => {
                self.in_commands = true;
                self.commands_depth = self.depth;
                self.command = None;
                self.command_handler = None;
            }
            "action" if self.in_commands => self.in_action = true,
            "event" if self.in_handlers => self.wanted = FormText::Event,
            "name" => self.start_name(),
            _ => {}
        }
    }

    fn start_name(&mut self) {
        if self.in_handlers {
            self.wanted = FormText::Handler;
        } else if self.in_commands && self.depth == self.commands_depth + 1 {
            self.wanted = FormText::Command;
        } else if self.in_action {
            self.wanted = FormText::CommandHandler;
        } else if let Some((item_depth, name)) = self.items.last() {
            // Имена подсказок и контекстных меню лежат глубже.
            if *item_depth + 1 == self.depth && name.is_none() {
                self.wanted = FormText::Item;
            }
        }
    }

    fn finish_text(&mut self) {
        let value = trimmed(self.text.as_str());
        self.text.clear();
        match self.wanted {
            FormText::Event => set_if_filled(&mut self.event, value),
            FormText::Handler => set_if_filled(&mut self.handler, value),
            FormText::Command => set_if_filled(&mut self.command, value),
            FormText::CommandHandler => set_if_filled(&mut self.command_handler, value),
            FormText::Item => {
                if let Some(item) = self.items.last_mut() {
                    set_if_filled(&mut item.1, value);
                }
            }
            FormText::None => {}
        }
        self.wanted = FormText::None;
    }

    fn end(&mut self, local: &str) {
        if self.wanted != FormText::None {
            self.finish_text();
        }
        match local {
            "handlers" => {
                let event = self.event.take();
                let handler = self.handler.take();
                if let (Some(event), Some(handler)) = (event, handler) {
                    let element = match self.items.last() {
                        Some((_, name)) => name.clone(),
                        None => None,
                    };
                    self.handlers.push(FormHandler {
                        event: form_event_to_russian(event.as_str()).to_string(),
                        handler,
                        element,
                        is_command: false,
                    });
                }
                self.in_handlers = false;
            }
            "action" => self.in_action = false,
            "formCommands" => {
                // Команда без процедуры (например, открытие формы) привязки не даёт.
                let command = self.command.take();
                let handler = self.command_handler.take();
                if let (Some(event), Some(handler)) = (command, handler) {
                    self.handlers.push(FormHandler {
                        event,
                        handler,
                        element: None,
                        is_command: true,
                    });
                }
                self.in_commands = false;
            }
            "items" => {
                self.items.pop();
            }
            _ => {}
        }
        self.depth = self.depth.saturating_sub(1);
    }
}

/// Обработчики `Form.form`. Ошибка разметки обрывает разбор, найденное остаётся.
pub fn parse_form_handlers(content: &str) -> Vec<FormHandler> {
    let mut reader = Reader::new(content);
    let mut parser = FormParser {
        handlers: Vec::new(),
        depth: 0,
        in_handlers: false,
        event: None,
        handler: None,
        in_commands: false,
        commands_depth: 0,
        in_action: false,
        command: None,
        command_handler: None,
        items: Vec::new(),
        wanted: FormText::None,
        text: String::new(),
    };
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => parser.start(local_name(name.as_str())),
            Ok(Event::Text(part)) => {
                if parser.wanted != FormText::None {
                    parser.text.push_str(part.as_str());
                }
            }
            Ok(Event::End { name }) => parser.end(local_name(name.as_str())),
            Ok(Event::Empty { .. }) => {
                parser.wanted = FormText::None;
                parser.text.clear();
            }
            Ok(Event::Eof) | Err(_) => return parser.handlers,
            Ok(_) => {}
        }
    }
}

/// Описание макета из `<templates>` объекта-владельца.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MdoTemplate {
    pub name: String,
    pub synonym: Option<String>,
    pub template_type: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum TemplateText {
    None,
    Name,
    Language,
    Synonym,
    Type,
}

struct TemplateParser {
    found: Vec<MdoTemplate>,
    depth: usize,
    inside: bool,
    in_synonym: bool,
    language: String,
    wanted: TemplateText,
    text: String,
}

impl TemplateParser {
    fn start(&mut self, local: &str) {
        self.depth += 1;
        if self.depth == 2 && local == "templates" {
            self.inside = true;
            // Вид по умолчанию EDT не пишет: это табличный документ.
            self.found.push(MdoTemplate {
                name: String::new(),
                synonym: None,
                template_type: "SpreadsheetDocument".to_string(),
            });
        } else if self.inside && self.depth == 3 {
            match local {
                "name" => self.wanted = TemplateText::Name,
                "synonym" => {
                    self.in_synonym = true;
                    self.language.clear();
                }
                "templateType" => self.wanted = TemplateText::Type,
                _ => {}
            }
        } else if self.inside && self.depth == 4 && self.in_synonym {
            match local {
                "key" => self.wanted = TemplateText::Language,
                "value" => self.wanted = TemplateText::Synonym,
                _ => {}
            }
        }
    }

    fn end(&mut self, local: &str) {
        if self.wanted != TemplateText::None {
            let value = trimmed(self.text.as_str());
            self.text.clear();
            if self.wanted == TemplateText::Language {
                self.language = value.clone();
            }
            if let Some(template) = self.found.last_mut() {
                if !value.is_empty() {
                    match self.wanted {
                        TemplateText::Name => {
                            if template.name.is_empty() {
                                template.name = value;
                            }
                        }
                        TemplateText::Synonym => {
                            // Подпись русская, иначе первая непустая.
                            if template.synonym.is_none() || self.language == "ru" {
                                template.synonym = Some(value);
                            }
                        }
                        TemplateText::Type => template.template_type = value,
                        _ => {}
                    }
                }
            }
            self.wanted = TemplateText::None;
        }
        if self.depth == 2 && local == "templates" {
            self.inside = false;
        }
        if local == "synonym" {
            self.in_synonym = false;
        }
        self.depth = self.depth.saturating_sub(1);
    }
}

/// Макеты объекта. Элементы без имени пропускаются.
pub fn parse_templates(content: &str) -> Vec<MdoTemplate> {
    let mut reader = Reader::new(content);
    let mut parser = TemplateParser {
        found: Vec::new(),
        depth: 0,
        inside: false,
        in_synonym: false,
        language: String::new(),
        wanted: TemplateText::None,
        text: String::new(),
    };
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => parser.start(local_name(name.as_str())),
            Ok(Event::Text(part)) => {
                if parser.wanted != TemplateText::None {
                    parser.text.push_str(part.as_str());
                }
            }
            Ok(Event::End { name }) => parser.end(local_name(name.as_str())),
            Ok(Event::Empty { .. }) => {
                parser.wanted = TemplateText::None;
                parser.text.clear();
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    let mut named: Vec<MdoTemplate> = Vec::new();
    for template in parser.found {
        if !template.name.is_empty() {
            named.push(template);
        }
    }
    named
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum SubscriptionText {
    None,
    Name,
    Event,
    Handler,
    Source,
    Belonging,
}

/// Подписка из `.mdo`. `None` — нет имени, а у своей подписки ещё и события
/// или обработчика.
pub fn parse_subscription(content: &str) -> Option<Subscription> {
    let mut reader = Reader::new(content);
    let mut depth = 0usize;
    let mut name: Option<String> = None;
    let mut event: Option<String> = None;
    let mut handler: Option<String> = None;
    let mut belonging: Option<String> = None;
    let mut sources: Vec<String> = Vec::new();
    let mut in_source = false;
    let mut wanted = SubscriptionText::None;
    let mut text = String::new();
    loop {
        match reader.next() {
            Ok(Event::Start { name: tag, .. }) => {
                depth += 1;
                let local = local_name(tag.as_str());
                if depth == 2 {
                    match local {
                        "name" if name.is_none() => wanted = SubscriptionText::Name,
                        "event" => wanted = SubscriptionText::Event,
                        "handler" => wanted = SubscriptionText::Handler,
                        "objectBelonging" => wanted = SubscriptionText::Belonging,
                        "source" => in_source = true,
                        _ => {}
                    }
                } else if in_source && local == "types" {
                    wanted = SubscriptionText::Source;
                }
            }
            Ok(Event::Text(part)) => {
                if wanted != SubscriptionText::None {
                    text.push_str(part.as_str());
                }
            }
            Ok(Event::End { name: tag }) => {
                if wanted != SubscriptionText::None {
                    let value = trimmed(text.as_str());
                    text.clear();
                    match wanted {
                        SubscriptionText::Name => set_if_filled(&mut name, value),
                        SubscriptionText::Event => set_if_filled(&mut event, value),
                        SubscriptionText::Handler => set_if_filled(&mut handler, value),
                        SubscriptionText::Belonging => set_if_filled(&mut belonging, value),
                        // Приставка та же, что в выгрузке Конфигуратора.
                        SubscriptionText::Source if !value.is_empty() => {
                            sources.push(format!("cfg:{value}"))
                        }
                        _ => {}
                    }
                    wanted = SubscriptionText::None;
                }
                if local_name(tag.as_str()) == "source" {
                    in_source = false;
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Empty { .. }) => {
                wanted = SubscriptionText::None;
                text.clear();
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    let name = name?;
    let adopted = belonging.as_deref() == Some("Adopted");
    let (event, handler) = subscriptions::event_and_handler(event, handler, adopted)?;
    let (handler_module, handler_proc) = subscriptions::split_handler(handler.as_str());
    Some(Subscription {
        name,
        event: event_to_russian(event.as_str()).to_string(),
        handler_module,
        handler_proc,
        sources,
        type_sets: Vec::new(),
        warnings: Vec::new(),
        adopted,
    })
}

/// Связь уровня конфигурации из `.mdo`.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigRef {
    pub kind: &'static str,
    pub to_object: String,
    pub from_path: String,
    pub is_composite: bool,
    pub is_universal: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum RefText {
    None,
    Plain(&'static str),
    Location,
    Type,
}

struct RefParser {
    depth: usize,
    /// Внутри `<content>` плана обмена или `<type>` определяемого типа.
    inside: bool,
    wanted: RefText,
    text: String,
    types: Vec<String>,
    found: Vec<ConfigRef>,
}

fn plain_ref(kind: &'static str, to_object: String, from_path: String) -> ConfigRef {
    ConfigRef {
        kind,
        to_object,
        from_path,
        is_composite: false,
        is_universal: false,
    }
}

impl RefParser {
    fn start(&mut self, meta_type: &str, local: &str) {
        self.depth += 1;
        match (meta_type, self.depth, local) {
            ("Subsystem", 2, "content") => self.wanted = RefText::Plain("subsystem_content"),
            ("ExchangePlan", 2, "content") => self.inside = true,
            ("ExchangePlan", 3, "mdObject") if self.inside => {
                self.wanted = RefText::Plain("exchange_plan_content")
            }
            ("DefinedType", 2, "type") => self.inside = true,
            ("DefinedType", 3, "types") if self.inside => self.wanted = RefText::Type,
            ("FunctionalOption", 2, "location") => self.wanted = RefText::Location,
            ("FunctionalOption", 2, "content") => {
                self.wanted = RefText::Plain("functional_option_content")
            }
            _ => {}
        }
    }

    fn end(&mut self, meta_type: &str, local: &str) {
        if self.wanted != RefText::None {
            let value = trimmed(self.text.as_str());
            self.text.clear();
            if !value.is_empty() {
                match self.wanted {
                    RefText::Plain(kind) => self.found.push(plain_ref(kind, value, String::new())),
                    RefText::Location => {
                        if let Some((object, raw)) = refs::split_location(value.as_str()) {
                            self.found
                                .push(plain_ref("functional_option_location", object, raw));
                        }
                    }
                    RefText::Type => self.types.push(types::edt_type_to_cfg(value.as_str())),
                    RefText::None => {}
                }
            }
            self.wanted = RefText::None;
        }
        let container = if meta_type == "ExchangePlan" {
            "content"
        } else {
            "type"
        };
        if local == container {
            self.inside = false;
        }
        self.depth = self.depth.saturating_sub(1);
    }
}

/// Состав подсистемы и плана обмена, цели определяемого типа, расположение и
/// состав функциональной опции. У прочих видов таких связей нет.
pub fn parse_config_refs(meta_type: &str, content: &str) -> Vec<ConfigRef> {
    match meta_type {
        "Subsystem" | "ExchangePlan" | "DefinedType" | "FunctionalOption" => {}
        _ => return Vec::new(),
    }
    let mut reader = Reader::new(content);
    let mut parser = RefParser {
        depth: 0,
        inside: false,
        wanted: RefText::None,
        text: String::new(),
        types: Vec::new(),
        found: Vec::new(),
    };
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => parser.start(meta_type, local_name(name.as_str())),
            Ok(Event::Text(part)) => {
                if parser.wanted != RefText::None {
                    parser.text.push_str(part.as_str());
                }
            }
            Ok(Event::End { name }) => parser.end(meta_type, local_name(name.as_str())),
            Ok(Event::Empty { .. }) => {
                parser.wanted = RefText::None;
                parser.text.clear();
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    let mut found = parser.found;
    let targets = types::targets_of(&parser.types);
    let is_composite = targets.len() > 1;
    for (to_object, is_universal) in targets {
        found.push(ConfigRef {
            kind: "defined_type_content",
            to_object,
            from_path: String::new(),
            is_composite,
            is_universal,
        });
    }
    found
}

/// Вид объекта из корневого тега `.mdo`. `None` — нет корня или имени: такой
/// файл оригинал пропускает. Если после корня есть ещё теги, вид берётся по
/// последнему из них, как в оригинале.
pub fn parse_meta_type(content: &str) -> Option<String> {
    let mut reader = Reader::new(content);
    let mut depth = 0usize;
    let mut meta_type: Option<String> = None;
    let mut named = false;
    let mut wanted = false;
    let mut text = String::new();
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) => {
                depth += 1;
                let local = local_name(name.as_str());
                if depth == 1 {
                    meta_type = Some(local.to_string());
                } else if depth == 2 {
                    match local {
                        // Начался состав объекта, шапка позади.
                        "attributes"
                        | "tabularSections"
                        | "dimensions"
                        | "resources"
                        | "addressingAttributes"
                        | "enumValues"
                        | "commands"
                        | "forms" => break,
                        "name" if !named => wanted = true,
                        _ => {}
                    }
                }
            }
            Ok(Event::Text(part)) => {
                if wanted {
                    text.push_str(part.as_str());
                }
            }
            Ok(Event::End { .. }) => {
                if wanted && !text.trim().is_empty() {
                    named = true;
                }
                wanted = false;
                text.clear();
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Empty { .. }) => {
                wanted = false;
                text.clear();
            }
            Ok(Event::Eof) | Err(_) => break,
            Ok(_) => {}
        }
    }
    if named { meta_type } else { None }
}

struct Objects {
    links: Links,
    subscriptions: HashSet<String>,
    templates: Vec<TemplateRow>,
}

fn add_object(
    object_dir: &str,
    type_dir: &str,
    scan: &Scan,
    seen: &mut Objects,
    data: &mut BslData,
) {
    let object = paths::file_name(object_dir);
    let mdo = paths::join(object_dir, format!("{object}.mdo").as_str());
    if !scan.is_file(mdo.as_str()) {
        return;
    }
    let content = match scan.read_text(mdo.as_str()) {
        Ok(content) => content,
        Err(_) => return,
    };
    let meta_type = match parse_meta_type(content.as_str()) {
        Some(meta_type) => meta_type,
        None => return,
    };
    let full_name = if meta_type.as_str() == "Subsystem" {
        match paths::subsystem_full_name(type_dir, mdo.as_str()) {
            Some(name) => name,
            None => return,
        }
    } else {
        format!("{meta_type}.{}", nfc(object))
    };
    for template in parse_templates(content.as_str()) {
        let row = templates::row_from_edt(scan, full_name.as_str(), object_dir, template);
        seen.templates.push(row);
    }
    if meta_type.as_str() == "EventSubscription" {
        if let Some(found) = parse_subscription(content.as_str()) {
            let path = paths::relative(scan.root.as_str(), mdo.as_str());
            subscriptions::push_edt(found, path, &mut seen.subscriptions, data);
        }
    }
    for found in parse_config_refs(meta_type.as_str(), content.as_str()) {
        let path = found.from_path.as_str();
        let mut row = refs::link(
            full_name.as_str(),
            path,
            found.to_object.as_str(),
            found.kind,
        );
        row.is_composite = found.is_composite;
        row.is_universal = found.is_universal;
        seen.links.push(row, data);
    }
}

fn folders_of(scan: &Scan, dir: &str) -> Vec<String> {
    let mut folders: Vec<String> = Vec::new();
    for entry in scan.list_dir(dir) {
        let path = paths::join(dir, entry.name.as_str());
        if !entry.is_file && scan.is_dir(path.as_str()) {
            folders.push(path);
        }
    }
    folders
}

/// Подписки, связи и паспорта макетов из всех `.mdo`, основа первой.
pub fn collect(
    sources: &[String],
    scan: &Scan,
    links: Links,
    data: &mut BslData,
) -> (Links, Vec<TemplateRow>) {
    let mut seen = Objects {
        links,
        subscriptions: HashSet::new(),
        templates: Vec::new(),
    };
    for src in sources {
        for type_dir in folders_of(scan, src.as_str()) {
            if paths::file_name(type_dir.as_str()) == "Configuration" {
                continue;
            }
            // Вложенные подсистемы докладываются в очередь по ходу обхода.
            let mut queue = folders_of(scan, type_dir.as_str());
            while let Some(object_dir) = queue.pop() {
                queue.extend(folders_of(
                    scan,
                    paths::join(object_dir.as_str(), "Subsystems").as_str(),
                ));
                add_object(
                    object_dir.as_str(),
                    type_dir.as_str(),
                    scan,
                    &mut seen,
                    data,
                );
            }
        }
    }
    (seen.links, seen.templates)
}
