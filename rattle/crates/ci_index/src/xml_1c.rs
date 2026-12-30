//! Объекты метаданных из XML-выгрузки 1С. Соответствует `parser/xml_1c.rs`;
//! разбор событий повторяет `quick-xml` 0.41 с настройками по умолчанию.

use ci_base::hash::sha256_hex;
use ci_base::types::{ParseResult, ParsedClass, ParsedVariable, empty_parse_result};

const METADATA_TYPES: [&str; 45] = [
    "Subsystem",
    "Catalog",
    "Document",
    "Enum",
    "Constant",
    "InformationRegister",
    "AccumulationRegister",
    "AccountingRegister",
    "CalculationRegister",
    "DataProcessor",
    "Report",
    "CommonModule",
    "ChartOfCharacteristicTypes",
    "ChartOfAccounts",
    "ChartOfCalculationTypes",
    "ExchangePlan",
    "BusinessProcess",
    "Task",
    "DocumentJournal",
    "FilterCriterion",
    "EventSubscription",
    "ScheduledJob",
    "FunctionalOption",
    "FunctionalOptionsParameter",
    "DefinedType",
    "CommonAttribute",
    "DocumentNumerator",
    "StyleItem",
    "SettingsStorage",
    "WSReference",
    "WebService",
    "HTTPService",
    "Style",
    "Language",
    "SessionParameter",
    "Role",
    "CommonForm",
    "CommonCommand",
    "CommandGroup",
    "CommonTemplate",
    "CommonPicture",
    "XDTOPackage",
    "Sequence",
    "Bot",
    "ExternalDataSource",
];

/// Событие разбора: промежутки — байты исходного текста.
enum Event {
    Start(usize, usize),
    End(usize, usize),
    /// `<a/>`
    Empty,
    Text(usize, usize),
    /// Имя сущности между `&` и `;`.
    Reference(usize, usize),
    /// Комментарий, CDATA, объявление: оригинал их пропускает.
    Other,
    /// Конец текста или ошибка разметки: оригинал в обоих случаях останавливается.
    Stop,
}

struct Reader {
    at: usize,
    /// Имена открытых тегов.
    open: Vec<(usize, usize)>,
}

fn is_space(byte: u8) -> bool {
    byte == b' ' || byte == b'\r' || byte == b'\n' || byte == b'\t'
}

fn find(bytes: &[u8], from: usize, wanted: u8) -> Option<usize> {
    let mut at = from;
    while at < bytes.len() {
        if bytes[at] == wanted {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// `>` вне кавычек.
fn tag_end(bytes: &[u8], from: usize) -> Option<usize> {
    let mut quote = 0u8;
    let mut at = from;
    while at < bytes.len() {
        let byte = bytes[at];
        if quote != 0 {
            if byte == quote {
                quote = 0;
            }
        } else if byte == b'>' {
            return Some(at);
        } else if byte == b'\'' || byte == b'"' {
            quote = byte;
        }
        at += 1;
    }
    None
}

/// `>`, перед которым с позиции `from` стоит `ending`.
fn end_after(bytes: &[u8], from: usize, ending: &[u8]) -> Option<usize> {
    let mut at = from + ending.len();
    while at < bytes.len() {
        if bytes[at] == b'>' && bytes[at - ending.len()..at] == *ending {
            return Some(at);
        }
        at += 1;
    }
    None
}

fn starts_at(bytes: &[u8], at: usize, wanted: &[u8]) -> bool {
    at <= bytes.len() && bytes[at..].starts_with(wanted)
}

/// Конец `<!DOCTYPE …>` с возможным внутренним подмножеством в `[…]`.
fn doctype_end(bytes: &[u8], from: usize) -> Option<usize> {
    let mut at = from;
    while at < bytes.len() {
        match bytes[at] {
            b'>' => return Some(at),
            b'\'' | b'"' => at = find(bytes, at + 1, bytes[at])? + 1,
            b'[' => {
                let closed = subset_end(bytes, at + 1)?;
                return find(bytes, closed + 1, b'>');
            }
            _ => at += 1,
        }
    }
    None
}

/// `]` внутреннего подмножества DTD.
fn subset_end(bytes: &[u8], from: usize) -> Option<usize> {
    let mut at = from;
    while at < bytes.len() {
        if bytes[at] == b']' {
            return Some(at);
        }
        if bytes[at] != b'<' {
            at += 1;
        } else if starts_at(bytes, at, b"<?") {
            at = end_after(bytes, at + 2, b"?")? + 1;
        } else if starts_at(bytes, at, b"<!--") {
            at = end_after(bytes, at + 4, b"--")? + 1;
        } else if starts_at(bytes, at, b"<!ENTITY")
            || starts_at(bytes, at, b"<!ATTLIST")
            || starts_at(bytes, at, b"<!NOTATION")
        {
            at = tag_end(bytes, at + 8)? + 1;
        } else {
            at = find(bytes, at + 1, b'>')? + 1;
        }
    }
    None
}

impl Reader {
    fn next(&mut self, bytes: &[u8]) -> Event {
        let from = self.at;
        if from >= bytes.len() {
            return Event::Stop;
        }
        if bytes[from] == b'<' {
            return self.markup(bytes);
        }
        let is_reference = bytes[from] == b'&';
        let mut at = from + if is_reference { 1 } else { 0 };
        while at < bytes.len() && bytes[at] != b'<' && bytes[at] != b'&' {
            if is_reference && bytes[at] == b';' {
                self.at = at + 1;
                return Event::Reference(from + 1, at);
            }
            at += 1;
        }
        self.at = at;
        if is_reference {
            Event::Stop
        } else {
            Event::Text(from, at)
        }
    }

    fn markup(&mut self, bytes: &[u8]) -> Event {
        let from = self.at;
        let second = if from + 1 < bytes.len() {
            bytes[from + 1]
        } else {
            return Event::Stop;
        };
        if second == b'!' {
            return self.declaration(bytes);
        }
        if second == b'?' {
            return match end_after(bytes, from + 1, b"?") {
                // `<?>` слишком коротко.
                Some(end) if end >= from + 3 => {
                    self.at = end + 1;
                    Event::Other
                }
                _ => Event::Stop,
            };
        }
        let end = match tag_end(bytes, from) {
            Some(end) => end,
            None => return Event::Stop,
        };
        self.at = end + 1;
        if second == b'/' {
            let start = from + 2;
            let mut stop = end;
            while stop > start && is_space(bytes[stop - 1]) {
                stop -= 1;
            }
            // Имя из одних пробелов `quick-xml` не обрезает.
            if stop == start {
                stop = end;
            }
            return match self.open.pop() {
                Some(name) if bytes[name.0..name.1] == bytes[start..stop] => {
                    Event::End(start, stop)
                }
                _ => Event::Stop,
            };
        }
        if bytes[end - 1] == b'/' {
            return Event::Empty;
        }
        let start = from + 1;
        let mut stop = start;
        while stop < end && !is_space(bytes[stop]) {
            stop += 1;
        }
        self.open.push((start, stop));
        Event::Start(start, stop)
    }

    fn declaration(&mut self, bytes: &[u8]) -> Event {
        let from = self.at;
        let end = if starts_at(bytes, from, b"<!--") {
            end_after(bytes, from + 4, b"--")
        } else if starts_at(bytes, from, b"<![CDATA[") {
            end_after(bytes, from + 9, b"]]")
        } else if from + 9 <= bytes.len()
            && bytes[from..from + 9].eq_ignore_ascii_case(b"<!DOCTYPE")
        {
            // Имя типа обязательно.
            doctype_end(bytes, from + 9).filter(|end: &usize| {
                bytes[from + 9..*end]
                    .iter()
                    .any(|byte: &u8| !is_space(*byte))
            })
        } else {
            None
        };
        match end {
            Some(end) => {
                self.at = end + 1;
                Event::Other
            }
            None => Event::Stop,
        }
    }
}

/// Раскрывает стандартные имена и числовые ссылки, незнакомые возвращает как были.
fn reference_text(name: &str) -> String {
    match name {
        "amp" => return "&".to_string(),
        "lt" => return "<".to_string(),
        "gt" => return ">".to_string(),
        "quot" => return "\"".to_string(),
        "apos" => return "'".to_string(),
        _ => {}
    }
    match name
        .strip_prefix('#')
        .and_then(|digits: &str| char_of(digits))
    {
        Some(c) => c.to_string(),
        None => format!("&{name};"),
    }
}

fn char_of(digits: &str) -> Option<char> {
    let (digits, radix) = match digits.strip_prefix('x') {
        Some(hex) => (hex, 16u32),
        None => (digits, 10u32),
    };
    let mut code = 0u32;
    for c in digits.chars() {
        let digit = c.to_digit(radix)?;
        code = code.checked_mul(radix)?.checked_add(digit)?;
    }
    // Пустое число и `&#0;` недопустимы.
    if code == 0 {
        None
    } else {
        char::from_u32(code)
    }
}

/// Дописывает текст, приводя `\r\n` и `\r` к `\n`.
fn append(out: &mut String, text: &str) {
    if !text.contains('\r') {
        out.push_str(text);
        return;
    }
    let mut after_return = false;
    for c in text.chars() {
        if c == '\r' {
            out.push('\n');
        } else if c != '\n' || !after_return {
            out.push(c);
        }
        after_return = c == '\r';
    }
}

fn without_prefix(tag: &str) -> &str {
    match tag.rfind(':') {
        Some(at) => &tag[at + 1..],
        None => tag,
    }
}

#[derive(Default)]
struct Context {
    /// Стек тегов: 1 — `Properties`, 2 — `Name`, 3 — `lang`, 0 — прочие.
    tags: Vec<u8>,
    object_type: Option<String>,
    object_name: Option<String>,
    object_synonym: Option<String>,
    properties_depth: usize,
    attribute_depth: usize,
    in_tabular: bool,
    tabular_name: Option<String>,
    in_form: bool,
    form_name: Option<String>,
    /// Внутри `Synonym` самого объекта.
    in_synonym: bool,
    reading_synonym: bool,
    /// Подписи объекта на всех языках.
    labels: Vec<String>,
    /// Язык подписи, которая сейчас читается.
    label_language: String,
    attribute_name: Option<String>,
    root_done: bool,
    attribute_line: usize,
    tabular_line: usize,
    form_line: usize,
    classes: Vec<ParsedClass>,
    variables: Vec<ParsedVariable>,
}

impl Context {
    fn open(&mut self, tag: &str, line: usize) {
        self.tags.push(match tag {
            "Properties" => 1,
            "Name" => 2,
            "lang" => 3,
            _ => 0,
        });
        for known in &METADATA_TYPES {
            if *known == tag {
                if self.object_type.is_none() {
                    self.object_type = Some(tag.to_string());
                }
                return;
            }
        }
        match tag {
            "Properties" => self.properties_depth += 1,
            "Attribute" => {
                self.attribute_depth += 1;
                if self.attribute_depth == 1 {
                    self.attribute_name = None;
                    self.attribute_line = line;
                }
            }
            "TabularSection" => {
                if !self.in_tabular {
                    self.in_tabular = true;
                    self.tabular_name = None;
                    self.tabular_line = line;
                }
            }
            "Form" => {
                self.in_form = true;
                self.form_name = None;
                self.form_line = line;
            }
            // У стандартных реквизитов объекта подписи свои, они лежат глубже.
            "Synonym" => {
                let depth = self.tags.len();
                self.in_synonym = depth > 1 && self.tags[depth - 2] == 1;
            }
            "content" => {
                if self.in_synonym && !self.root_done {
                    self.reading_synonym = true;
                }
            }
            _ => {}
        }
    }

    fn text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let depth = self.tags.len();
        if self.in_synonym && depth > 0 && self.tags[depth - 1] == 3 {
            self.label_language = text.to_string();
            return;
        }
        if self.reading_synonym {
            self.labels.push(text.to_string());
            // Русская подпись главнее, иначе первая непустая.
            if self.object_synonym.is_none() || self.label_language == "ru" {
                self.object_synonym = Some(text.to_string());
            }
            return;
        }
        if depth < 2 || self.tags[depth - 2] != 1 || self.tags[depth - 1] != 2 {
            return;
        }
        if self.attribute_depth > 0 {
            if self.attribute_depth == 1 && self.attribute_name.is_none() {
                self.attribute_name = Some(text.to_string());
            }
        } else if self.in_tabular && self.tabular_name.is_none() {
            self.classes.push(ParsedClass {
                name: format!("ТабличнаяЧасть.{text}"),
                line_start: self.tabular_line,
                line_end: self.tabular_line,
                bases: Some("TabularSection".to_string()),
                docstring: None,
                body: String::new(),
                node_hash: sha256_hex(format!("tabular_section:{text}").as_bytes()),
            });
            self.tabular_name = Some(text.to_string());
        } else if self.in_form && self.form_name.is_none() {
            self.form_name = Some(text.to_string());
        } else if self.object_type.is_some() && self.object_name.is_none() && !self.in_tabular {
            self.object_name = Some(text.to_string());
        }
    }

    fn close(&mut self, tag: &str) {
        match tag {
            "Properties" => {
                self.properties_depth = self.properties_depth.saturating_sub(1);
                if self.properties_depth == 0 && self.object_name.is_some() {
                    self.root_done = true;
                }
            }
            "Attribute" => {
                self.attribute_depth = self.attribute_depth.saturating_sub(1);
                if self.attribute_depth == 0 {
                    if let Some(name) = self.attribute_name.take() {
                        let parent = match &self.tabular_name {
                            Some(name) => Some(name.clone()),
                            None => self.object_name.clone(),
                        };
                        let line = self.attribute_line;
                        self.variables.push(ParsedVariable {
                            name,
                            value: parent,
                            line,
                        });
                    }
                }
            }
            "TabularSection" => {
                self.in_tabular = false;
                self.tabular_name = None;
            }
            "Form" => {
                if let Some(name) = self.form_name.take() {
                    self.variables.push(ParsedVariable {
                        name: format!("Форма.{name}"),
                        value: self.object_name.clone(),
                        line: self.form_line,
                    });
                }
                self.in_form = false;
            }
            "Synonym" => {
                self.in_synonym = false;
                self.reading_synonym = false;
            }
            "content" => self.reading_synonym = false,
            _ => {}
        }
        self.tags.pop();
    }
}

/// Разбор выгрузки. `None` — это не она: ни объекта, ни реквизитов.
pub fn parse(source: &str) -> Option<ParseResult> {
    let whole = source.as_bytes();
    let probe = &whole[..if whole.len() < 500 { whole.len() } else { 500 }];
    if !contains(probe, b"<MetaDataObject") {
        return None;
    }
    // `quick-xml` не учитывает снятую метку порядка байтов в позиции, и счёт
    // строк оригинала отстаёт на её три байта.
    let skipped = if whole.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let body = &source[skipped..];
    let bytes = body.as_bytes();
    let mut reader = Reader {
        at: 0,
        open: Vec::new(),
    };
    let mut context = Context::default();
    let mut text = String::new();
    let mut line = 1;
    let mut counted = 0;
    loop {
        let event = reader.next(bytes);
        while counted < reader.at {
            if whole[counted] == b'\n' {
                line += 1;
            }
            counted += 1;
        }
        match event {
            Event::Start(from, to) => context.open(without_prefix(&body[from..to]), line),
            Event::End(from, to) => {
                context.text(text.trim());
                text.clear();
                context.close(without_prefix(&body[from..to]));
            }
            Event::Empty => text.clear(),
            Event::Text(from, to) => append(&mut text, &body[from..to]),
            Event::Reference(from, to) => text.push_str(&reference_text(&body[from..to])),
            Event::Other => {}
            Event::Stop => break,
        }
    }
    finish(context, source)
}

/// Подписи объекта, кроме основной, по одной в строке: `search_class` находит
/// объект по подписи на любом языке.
fn other_labels(labels: &[String], main: &Option<String>) -> String {
    let mut body = String::new();
    for label in labels {
        if Some(label) == main.as_ref() {
            continue;
        }
        if !body.is_empty() {
            body.push('\n');
        }
        body.push_str(label);
    }
    body
}

fn contains(bytes: &[u8], wanted: &[u8]) -> bool {
    let mut at = 0;
    while at + wanted.len() <= bytes.len() {
        if starts_at(bytes, at, wanted) {
            return true;
        }
        at += 1;
    }
    false
}

fn finish(context: Context, source: &str) -> Option<ParseResult> {
    let mut result = empty_parse_result(source);
    if let (Some(kind), Some(name)) = (context.object_type, context.object_name) {
        result.classes.push(ParsedClass {
            node_hash: sha256_hex(format!("{kind}:{name}").as_bytes()),
            name,
            line_start: 1,
            line_end: result.lines_total,
            bases: Some(kind),
            body: other_labels(&context.labels, &context.object_synonym),
            docstring: context.object_synonym,
        });
    }
    for class in context.classes {
        result.classes.push(class);
    }
    result.variables = context.variables;
    if result.classes.is_empty() && result.variables.is_empty() {
        None
    } else {
        Some(result)
    }
}
