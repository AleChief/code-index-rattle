//! Общее для разборщиков выгрузки Конфигуратора.

use ci_xml::{Event, Reader};

/// Имя тега без префикса, отрезанного по ПЕРВОМУ двоеточию: так режут имена
/// разборщики Конфигуратора в оригинале. EDT и схемы компоновки режут по
/// последнему, это `ci_xml::local_name`.
pub fn first_local(name: &str) -> &str {
    match name.find(':') {
        Some(at) => &name[at + 1..],
        None => name,
    }
}

pub fn trimmed(text: &str) -> String {
    text.trim().to_string()
}

/// Причина ошибки разметки без её вида: такой текст даёт `root_cause()` ошибки
/// `quick-xml`.
pub fn root_cause(message: &str) -> &str {
    for kind in ["syntax error: ", "ill-formed document: "] {
        if let Some(cause) = message.strip_prefix(kind) {
            return cause;
        }
    }
    message
}

/// Непустые тексты элементов `item`. С `container` — только внутри него.
/// Ошибка разметки отбрасывает весь файл.
pub fn item_texts(
    content: &str,
    container: Option<&str>,
    item: &str,
) -> Result<Vec<String>, String> {
    let mut reader = Reader::new(content);
    let mut found: Vec<String> = Vec::new();
    let mut inside = container.is_none();
    let mut expected = false;
    let mut text = String::new();
    loop {
        let event = match reader.next() {
            Ok(event) => event,
            Err(error) => {
                return Err(format!(
                    "ошибка парсинга на позиции {}: {}",
                    reader.offset(),
                    error.message
                ));
            }
        };
        match event {
            Event::Start { name, .. } => {
                let local = first_local(name.as_str());
                if container == Some(local) {
                    inside = true;
                } else if inside && local == item {
                    expected = true;
                }
            }
            Event::Text(part) => {
                if expected {
                    text.push_str(part.as_str());
                }
            }
            Event::End { name } => {
                if expected {
                    let value = trimmed(text.as_str());
                    text.clear();
                    if !value.is_empty() {
                        found.push(value);
                    }
                    expected = false;
                }
                if container == Some(first_local(name.as_str())) {
                    inside = false;
                }
            }
            Event::Empty { .. } => {
                expected = false;
                text.clear();
            }
            Event::Eof => return Ok(found),
            _ => {}
        }
    }
}

/// Первый непустой текст элемента `tag`. `stop` — тег, за которым не ищут.
/// `strict` — любой другой открывающий тег сбрасывает ожидание текста.
pub fn first_text(content: &str, tag: &str, stop: Option<&str>, strict: bool) -> Option<String> {
    let mut reader = Reader::new(content);
    let mut expected = false;
    let mut text = String::new();
    loop {
        let event = match reader.next() {
            Ok(event) => event,
            Err(_) => return None,
        };
        match event {
            Event::Start { name, .. } => {
                let local = first_local(name.as_str());
                if stop == Some(local) {
                    return None;
                }
                if local == tag {
                    expected = true;
                } else if strict {
                    expected = false;
                }
            }
            Event::Text(part) => {
                if expected {
                    text.push_str(part.as_str());
                }
            }
            Event::End { .. } => {
                if expected {
                    let value = trimmed(text.as_str());
                    text.clear();
                    expected = false;
                    if !value.is_empty() {
                        return Some(value);
                    }
                }
            }
            Event::Empty { .. } => {
                expected = false;
                text.clear();
            }
            Event::Eof => return None,
            _ => {}
        }
    }
}

/// `<ObjectBelonging>` из шапки объекта расширения: `Adopted` или `Native`.
pub fn object_belonging(content: &str) -> Option<String> {
    first_text(content, "ObjectBelonging", Some("ChildObjects"), true)
}

/// Вид макета из `<TemplateType>`.
pub fn template_type(content: &str) -> Option<String> {
    first_text(content, "TemplateType", None, false)
}
