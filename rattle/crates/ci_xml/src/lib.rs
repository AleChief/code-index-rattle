//! Потоковый разбор XML вместо `quick-xml`.
//!
//! Повторяет `quick-xml` 0.41 с настройками по умолчанию: те же события, те же
//! места и тексты ошибок. Текст разбирается за один проход, без рекурсии.

mod attributes;
mod scan;
mod text;

use attributes::Mode;

#[derive(Debug, Clone, PartialEq)]
pub struct Attribute {
    /// Имя с префиксом, как в файле: `xsi:type`.
    pub name: String,
    /// Значение после раскрытия сущностей.
    pub value: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Среди атрибутов нет тех, что `quick-xml` вернул бы ошибкой: повторов,
    /// значений без кавычек и значений с незнакомой сущностью. Все подряд даёт
    /// [`Reader::attributes_unchecked`].
    Start {
        name: String,
        attributes: Vec<Attribute>,
    },
    /// `<a/>`. Событие `End` за ним не следует, как в `quick-xml`.
    Empty {
        name: String,
        attributes: Vec<Attribute>,
    },
    End {
        name: String,
    },
    /// Текст после раскрытия сущностей, пробелы сохранены. Незнакомая сущность
    /// остаётся как есть (`&имя;`), конец строки всегда `\n`.
    Text(String),
    CData(String),
    /// Комментарий, объявление, DOCTYPE или инструкция.
    Other,
    /// Конец файла. Незакрытые теги `quick-xml` ошибкой не считает: их число
    /// показывает [`Reader::depth`].
    Eof,
}

#[derive(Debug, Clone, PartialEq)]
pub struct XmlError {
    pub message: String,
    pub offset: usize,
}

/// Имя без префикса: `v8:Type` → `Type`.
pub fn local_name(name: &str) -> &str {
    match name.rfind(':') {
        Some(at) => &name[at + 1..],
        None => name,
    }
}

/// Чем повреждён документ: первая ошибка разметки или обрыв. `None` — документ целый. Нужно там,
/// где разборщик берёт из файла, что смог, и об остальном молчит.
pub fn damage(text: &str) -> Option<String> {
    let mut reader = Reader::new(text);
    let mut has_root = false;
    loop {
        match reader.next() {
            Ok(Event::Start { name, .. }) | Ok(Event::Empty { name, .. }) => {
                // Метки слияния git разбор принимает за тег с именем `<<<<<<<`.
                if name.contains('<') {
                    return Some(format!(
                        "ошибка разметки на позиции {}: лишний знак <",
                        reader.offset()
                    ));
                }
                has_root = true;
            }
            Ok(Event::Eof) if reader.depth() > 0 => {
                return Some(format!(
                    "файл оборван, не закрыто элементов: {}",
                    reader.depth()
                ));
            }
            Ok(Event::Eof) if !has_root => return Some("корневого элемента нет".to_string()),
            Ok(Event::Eof) => return None,
            Ok(_) => {}
            Err(error) => {
                return Some(format!(
                    "ошибка разметки на позиции {}: {}",
                    reader.offset(),
                    error.message
                ));
            }
        }
    }
}

pub struct Reader {
    text: String,
    at: usize,
    open: Vec<String>,
    /// После синтаксической ошибки дальше только `Eof`.
    done: bool,
    /// Место последней ошибки, `error_position` в `quick-xml`.
    failed_at: usize,
    /// Атрибуты последнего открывающего тега: от конца имени до `>` или `/>`.
    tag: (usize, usize),
}

impl Reader {
    /// BOM в начале пропускается.
    pub fn new(text: &str) -> Reader {
        let body = match text.strip_prefix('\u{FEFF}') {
            Some(rest) => rest,
            None => text,
        };
        Reader {
            text: body.to_string(),
            at: 0,
            open: Vec::new(),
            done: false,
            failed_at: 0,
            tag: (0, 0),
        }
    }

    /// Следующее событие. После ошибки `syntax error` идёт только `Eof`, после
    /// `ill-formed document` разбор можно продолжить.
    pub fn next(&mut self) -> Result<Event, XmlError> {
        let len = self.text.len();
        if self.done || self.at >= len {
            self.done = true;
            return Ok(Event::Eof);
        }
        if self.text.as_bytes()[self.at] == b'<' {
            return self.markup();
        }
        let start = self.at;
        let mut out = String::new();
        self.at = text::read(self.text.as_str(), start, &mut out);
        if self.at > start {
            return Ok(Event::Text(out));
        }
        // На месте — `&` без `;` до следующей разметки.
        self.at = scan::reference_stop(self.text.as_bytes(), start);
        self.ill_formed(
            "entity or character reference not closed: `;` not found before end of input",
            start,
        )
    }

    /// Смещение в байтах, где кончилось последнее событие; BOM не считается.
    pub fn offset(&self) -> usize {
        self.at
    }

    /// Разбираемый текст без BOM: к нему относятся все смещения.
    pub fn source(&self) -> &str {
        self.text.as_str()
    }

    /// Сколько тегов открыто и ещё не закрыто.
    pub fn depth(&self) -> usize {
        self.open.len()
    }

    /// Атрибуты последнего открывающего тега без отсева: с повторами, а вместо
    /// нераскрытого значения — пустая строка. Как `attributes().with_checks(false)`
    /// и `normalized_value().unwrap_or_default()` в `quick-xml`.
    pub fn attributes_unchecked(&self) -> Vec<Attribute> {
        attributes::read(self.text.as_str(), self.tag.0, self.tag.1, Mode::Unchecked)
    }

    /// То же, но повторы пропускаются: `attributes().flatten()` в `quick-xml` не видит
    /// повтора, а нераскрытое значение отдаёт.
    pub fn attributes_blank(&self) -> Vec<Attribute> {
        attributes::read(self.text.as_str(), self.tag.0, self.tag.1, Mode::Blank)
    }

    /// Атрибуты последнего открывающего тега со значениями как в файле: сущности
    /// не раскрыты. Как `attributes().flatten()` и поле `value` в `quick-xml`.
    pub fn attributes_raw(&self) -> Vec<Attribute> {
        attributes::read(self.text.as_str(), self.tag.0, self.tag.1, Mode::Raw)
    }

    /// Пропускает всё до закрывающего тега `name` включительно; открывающий уже
    /// прочитан. Возвращает начало и конец содержимого в [`Reader::source`].
    pub fn read_to_end(&mut self, name: &str) -> Result<(usize, usize), XmlError> {
        let start = self.at;
        let mut depth = 0usize;
        loop {
            let end = self.at;
            match self.next()? {
                Event::Start { name: tag, .. } => {
                    if tag.as_str() == name {
                        depth += 1;
                    }
                }
                Event::End { name: tag } => {
                    if tag.as_str() == name {
                        if depth == 0 {
                            return Ok((start, end));
                        }
                        depth -= 1;
                    }
                }
                Event::Eof => {
                    return Err(XmlError {
                        message: format!(
                            "ill-formed document: start tag not closed: `</{}>` not found before end of input",
                            name
                        ),
                        offset: self.failed_at,
                    });
                }
                _ => {}
            }
        }
    }

    /// После такой ошибки разбор закончен.
    fn syntax(&mut self, message: &str, offset: usize) -> Result<Event, XmlError> {
        self.done = true;
        self.failed_at = offset;
        Err(XmlError {
            message: format!("syntax error: {}", message),
            offset,
        })
    }

    /// После такой ошибки можно читать дальше.
    fn ill_formed(&mut self, message: &str, offset: usize) -> Result<Event, XmlError> {
        self.failed_at = offset;
        Err(XmlError {
            message: format!("ill-formed document: {}", message),
            offset,
        })
    }

    /// `self.at` указывает на `<`.
    fn markup(&mut self) -> Result<Event, XmlError> {
        let start = self.at;
        let len = self.text.len();
        if start + 1 >= len {
            return self.syntax(scan::UNCLOSED_TAG, start);
        }
        let next = self.text.as_bytes()[start + 1];
        if next == b'!' {
            return self.bang(start);
        }
        if next == b'?' {
            return self.instruction(start);
        }
        let end = match scan::tag_end(self.text.as_bytes(), start) {
            Ok(end) => end,
            Err(message) => {
                self.at = len;
                return self.syntax(message, start);
            }
        };
        self.at = end + 1;
        if next == b'/' {
            return self.end_tag(start, end);
        }
        let mut stop = end;
        let empty = end > start + 1 && self.text.as_bytes()[end - 1] == b'/';
        if empty {
            stop = end - 1;
        }
        let name_end = scan::name_end(self.text.as_bytes(), start + 1, stop);
        let name = text::slice(self.text.as_str(), start + 1, name_end).to_string();
        self.tag = (name_end, stop);
        let attributes = attributes::read(self.text.as_str(), name_end, stop, Mode::Checked);
        if empty {
            return Ok(Event::Empty { name, attributes });
        }
        self.open.push(name.clone());
        Ok(Event::Start { name, attributes })
    }

    /// `</имя>`: `start` — место `<`, `end` — место `>`.
    fn end_tag(&mut self, start: usize, end: usize) -> Result<Event, XmlError> {
        let stop = scan::trim_end(self.text.as_bytes(), start + 2, end);
        let name = text::slice(self.text.as_str(), start + 2, stop).to_string();
        match self.open.pop() {
            None => {
                let message = format!("close tag `</{}>` does not match any open tag", name);
                self.ill_formed(message.as_str(), start)
            }
            Some(expected) => {
                if expected != name {
                    let message =
                        format!("expected `</{}>`, but `</{}>` was found", expected, name);
                    return self.ill_formed(message.as_str(), start);
                }
                Ok(Event::End { name })
            }
        }
    }

    fn instruction(&mut self, start: usize) -> Result<Event, XmlError> {
        let end = scan::instruction_end(self.text.as_bytes(), start);
        let message = scan::instruction_error(self.text.as_bytes(), start);
        match end {
            None => {
                self.at = self.text.len();
                self.syntax(message, start)
            }
            Some(end) => {
                self.at = end + 1;
                // `<?>`: один и тот же знак открывает и закрывает.
                if end < start + 3 {
                    return self.syntax(message, start);
                }
                Ok(Event::Other)
            }
        }
    }

    /// `<!--`, `<![CDATA[` или `<!DOCTYPE`.
    fn bang(&mut self, start: usize) -> Result<Event, XmlError> {
        let kind = match scan::bang_kind(self.text.as_bytes(), start) {
            Some(kind) => kind,
            None => return self.syntax("unknown or missed symbol in markup", start),
        };
        let end = match scan::bang_end(self.text.as_bytes(), start, kind) {
            Some(end) => end,
            None => {
                self.at = self.text.len();
                return self.syntax(scan::bang_error(kind), start);
            }
        };
        self.at = end + 1;
        if !scan::bang_starts_well(self.text.as_bytes(), start, kind) {
            return self.syntax(scan::bang_error(kind), start);
        }
        match kind {
            scan::Bang::Comment => Ok(Event::Other),
            scan::Bang::CData => Ok(Event::CData(
                text::slice(self.text.as_str(), start + 9, end - 2).to_string(),
            )),
            scan::Bang::Doctype => {
                if scan::only_space(self.text.as_bytes(), start + 9, end) {
                    return self.ill_formed(
                        "`<!DOCTYPE>` declaration does not contain a name of a document type",
                        end,
                    );
                }
                Ok(Event::Other)
            }
        }
    }
}
