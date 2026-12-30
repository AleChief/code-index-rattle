//! Чтение полей TOML с проверкой типов. Тексты ошибок — как у `serde` и `toml`.

use ci_toml::{Item, Table, Value, error_at};

/// Значение: обычное или одна из таблиц `[[...]]`.
#[derive(Clone, Copy)]
pub enum View<'a> {
    Item(&'a Item),
    Table(&'a Table),
}

/// Поле таблицы, известное читателю.
pub struct Entry<'a> {
    pub name: &'static str,
    pub value: View<'a>,
}

/// Раздел настроек: его поля и место, на которое указывает ошибка о пропущенном поле.
pub struct Section<'a> {
    pub entries: Vec<Entry<'a>>,
    /// `None` — таблица; иначе раздел записан массивом и в нём столько значений.
    length: Option<usize>,
    start: usize,
    end: usize,
}

/// Описание раздела: имя типа оригинала и имена полей по порядку.
pub struct Shape {
    pub name: &'static str,
    pub fields: &'static [&'static str],
    /// Незнакомое поле — ошибка, а не повод его пропустить.
    pub is_strict: bool,
}

pub struct Reader<'a> {
    pub text: &'a str,
}

fn quoted(text: &str) -> String {
    format!("{text:?}")
}

/// Дробные числа `serde` всегда пишет с точкой.
fn float_text(number: f64) -> String {
    let mut text = number.to_string();
    if number.is_finite() && !text.contains('.') {
        text.push_str(".0");
    }
    text
}

impl<'a> View<'a> {
    fn place(&self) -> (usize, usize) {
        match self {
            View::Item(item) => (item.start, item.end),
            View::Table(table) => table.span(),
        }
    }

    /// Что нашлось вместо ожидаемого.
    fn found(&self) -> String {
        let value = match self {
            View::Item(item) => &item.value,
            View::Table(_) => return "map".to_string(),
        };
        match value {
            Value::Text(text) => format!("string {}", quoted(text.as_str())),
            Value::Int(number) => format!("integer `{number}`"),
            Value::Float(number) => format!("floating point `{}`", float_text(*number)),
            Value::Bool(flag) => format!("boolean `{flag}`"),
            Value::Array(_) | Value::Tables(_) => "sequence".to_string(),
            Value::Time(_) | Value::Inline(_) | Value::Table(_) => "map".to_string(),
        }
    }
}

impl<'a> Reader<'a> {
    fn fail(&self, view: View<'a>, message: &str) -> String {
        let (start, end) = view.place();
        error_at(self.text, start, end, message)
    }

    fn wrong_type(&self, view: View<'a>, expected: &str) -> String {
        let message = format!("invalid type: {}, expected {expected}", view.found());
        self.fail(view, message.as_str())
    }

    fn wrong_value(&self, view: View<'a>, expected: &str) -> String {
        let message = format!("invalid value: {}, expected {expected}", view.found());
        self.fail(view, message.as_str())
    }

    /// Поля раздела. Как и `serde`, принимает раздел, записанный массивом: тогда
    /// значения идут в порядке полей.
    pub fn section(&self, view: View<'a>, shape: &Shape) -> Result<Section<'a>, String> {
        let (start, end) = view.place();
        let mut section = Section {
            entries: Vec::new(),
            length: None,
            start,
            end,
        };
        match view {
            View::Table(table) => self.fields(table, shape, &mut section)?,
            View::Item(item) => match &item.value {
                Value::Table(table) | Value::Inline(table) => {
                    self.fields(table, shape, &mut section)?;
                }
                Value::Array(items) => {
                    section.length = Some(items.len());
                    let mut i = 0;
                    while i < items.len() && i < shape.fields.len() {
                        section.entries.push(Entry {
                            name: shape.fields[i],
                            value: View::Item(&items[i]),
                        });
                        i += 1;
                    }
                }
                Value::Tables(tables) => {
                    section.length = Some(tables.len());
                    let mut i = 0;
                    while i < tables.len() && i < shape.fields.len() {
                        section.entries.push(Entry {
                            name: shape.fields[i],
                            value: View::Table(&tables[i]),
                        });
                        i += 1;
                    }
                }
                _ => {
                    let expected = format!("struct {}", shape.name);
                    return Err(self.wrong_type(view, expected.as_str()));
                }
            },
        }
        Ok(section)
    }

    /// Поля идут в порядке текста: первой сообщается та ошибка, что стоит раньше.
    fn fields(
        &self,
        table: &'a Table,
        shape: &Shape,
        section: &mut Section<'a>,
    ) -> Result<(), String> {
        for field in table.all() {
            let mut known = None;
            for name in shape.fields {
                if *name == field.key.as_str() {
                    known = Some(*name);
                }
            }
            match known {
                Some(name) => section.entries.push(Entry {
                    name,
                    value: View::Item(&field.item),
                }),
                // Ошибка о незнакомом поле ждёт своей очереди за ошибками перед ней.
                None if shape.is_strict => section.entries.push(Entry {
                    name: "",
                    value: View::Item(&field.item),
                }),
                None => {}
            }
        }
        Ok(())
    }

    /// Ошибка о поле, которого нет в `shape`; нужна только строгим разделам.
    pub fn unknown_field(&self, view: View<'a>, owner: View<'a>, shape: &Shape) -> String {
        let table = match owner {
            View::Table(table) => table,
            View::Item(item) => match &item.value {
                Value::Table(table) | Value::Inline(table) => table,
                _ => return self.wrong_type(owner, shape.name),
            },
        };
        let (value_start, _) = view.place();
        for field in table.all() {
            if field.item.start == value_start {
                let mut names = Vec::new();
                for name in shape.fields {
                    names.push(format!("`{name}`"));
                }
                let message = format!(
                    "unknown field `{}`, expected one of {}",
                    field.key,
                    names.join(", ")
                );
                return error_at(self.text, field.start, field.end, message.as_str());
            }
        }
        self.wrong_type(owner, shape.name)
    }

    pub fn missing(&self, section: &Section<'a>, shape: &Shape, name: &str) -> String {
        let message = match section.length {
            None => format!("missing field `{name}`"),
            Some(length) => format!(
                "invalid length {length}, expected struct {} with {} elements",
                shape.name,
                shape.fields.len()
            ),
        };
        error_at(self.text, section.start, section.end, message.as_str())
    }

    pub fn text(&self, view: View<'a>) -> Result<String, String> {
        self.any_text(view, "a string")
    }

    /// Как `text`, но самого значения в ошибке нет: только его тип.
    pub fn secret(&self, view: View<'a>) -> Result<String, String> {
        match self.text(view) {
            Ok(text) => Ok(text),
            Err(_) => {
                let found = view.found();
                let kind = match found.find(" `") {
                    Some(at) => &found[..at],
                    None => found.as_str(),
                };
                Err(self.fail(
                    view,
                    format!("invalid type: {kind}, expected a string").as_str(),
                ))
            }
        }
    }

    pub fn path(&self, view: View<'a>) -> Result<String, String> {
        self.any_text(view, "path string")
    }

    fn any_text(&self, view: View<'a>, expected: &str) -> Result<String, String> {
        if let View::Item(item) = view {
            if let Value::Text(text) = &item.value {
                return Ok(text.clone());
            }
        }
        Err(self.wrong_type(view, expected))
    }

    pub fn flag(&self, view: View<'a>) -> Result<bool, String> {
        if let View::Item(item) = view {
            if let Value::Bool(flag) = &item.value {
                return Ok(*flag);
            }
        }
        Err(self.wrong_type(view, "a boolean"))
    }

    /// Целое от `least` до `most`; `expected` — имя типа в сообщении.
    fn whole(&self, view: View<'a>, least: u64, most: u64, expected: &str) -> Result<u64, String> {
        if let View::Item(item) = view {
            if let Value::Int(number) = &item.value {
                return match u64::try_from(*number) {
                    Ok(number) if number >= least && number <= most => Ok(number),
                    _ => Err(self.wrong_value(view, expected)),
                };
            }
        }
        Err(self.wrong_type(view, expected))
    }

    pub fn port(&self, view: View<'a>) -> Result<u16, String> {
        Ok(self.whole(view, 0, u64::from(u16::MAX), "u16")? as u16)
    }

    pub fn small(&self, view: View<'a>) -> Result<u32, String> {
        Ok(self.whole(view, 0, u64::from(u32::MAX), "u32")? as u32)
    }

    pub fn positive(&self, view: View<'a>) -> Result<u32, String> {
        Ok(self.whole(view, 1, u64::from(u32::MAX), "a nonzero u32")? as u32)
    }

    pub fn long(&self, view: View<'a>) -> Result<u64, String> {
        self.whole(view, 0, u64::MAX, "u64")
    }

    pub fn size(&self, view: View<'a>) -> Result<usize, String> {
        Ok(self.whole(view, 0, usize::MAX as u64, "usize")? as usize)
    }

    pub fn list(&self, view: View<'a>) -> Result<Vec<View<'a>>, String> {
        let mut out = Vec::new();
        if let View::Item(item) = view {
            match &item.value {
                Value::Array(items) => {
                    for item in items {
                        out.push(View::Item(item));
                    }
                    return Ok(out);
                }
                Value::Tables(tables) => {
                    for table in tables {
                        out.push(View::Table(table));
                    }
                    return Ok(out);
                }
                _ => {}
            }
        }
        Err(self.wrong_type(view, "a sequence"))
    }

    pub fn texts(&self, view: View<'a>) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for item in self.list(view)? {
            out.push(self.text(item)?);
        }
        Ok(out)
    }
}
