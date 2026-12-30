//! Что клиент сообщает о себе в `initialize` или в `_meta` каждого запроса. Порту эти
//! сведения не нужны, но `rmcp` отвергает в них неверные типы: клиент с такой ошибкой должен
//! узнать о ней от любого из двух серверов одинаково.

use ci_json::Json;

/// Необязательное поле: `null` — то же, что его отсутствие.
fn optional(object: &Json, name: &str, is_valid: fn(&Json) -> bool) -> bool {
    match object.get(name) {
        None | Some(Json::Null) => true,
        Some(value) => is_valid(value),
    }
}

fn required(object: &Json, name: &str, is_valid: fn(&Json) -> bool) -> bool {
    match object.get(name) {
        Some(value) => is_valid(value),
        None => false,
    }
}

fn is_text(value: &Json) -> bool {
    value.as_str().is_some()
}

fn is_flag(value: &Json) -> bool {
    matches!(value, Json::Bool(_))
}

fn is_object(value: &Json) -> bool {
    value.as_object().is_some()
}

fn is_list_of(value: &Json, is_valid: fn(&Json) -> bool) -> bool {
    let Json::Array(items) = value else {
        return false;
    };
    for item in items {
        if !is_valid(item) {
            return false;
        }
    }
    true
}

fn is_texts(value: &Json) -> bool {
    is_list_of(value, is_text)
}

/// Дополнения: у каждого имени свой объект.
fn is_extensions(value: &Json) -> bool {
    let Json::Object(fields) = value else {
        return false;
    };
    for (_, extension) in fields {
        if !is_object(extension) {
            return false;
        }
    }
    true
}

fn is_roots(value: &Json) -> bool {
    is_object(value) && optional(value, "listChanged", is_flag)
}

fn is_sampling(value: &Json) -> bool {
    is_object(value) && optional(value, "tools", is_object) && optional(value, "context", is_object)
}

fn is_form(value: &Json) -> bool {
    is_object(value) && optional(value, "schemaValidation", is_flag)
}

fn is_elicitation(value: &Json) -> bool {
    is_object(value) && optional(value, "form", is_form) && optional(value, "url", is_object)
}

/// Возможности клиента.
pub fn is_capabilities(value: &Json) -> bool {
    is_object(value)
        && optional(value, "experimental", is_extensions)
        && optional(value, "extensions", is_extensions)
        && optional(value, "roots", is_roots)
        && optional(value, "sampling", is_sampling)
        && optional(value, "elicitation", is_elicitation)
}

fn is_theme(value: &Json) -> bool {
    matches!(value.as_str(), Some("light" | "dark"))
}

fn is_icon(value: &Json) -> bool {
    required(value, "src", is_text)
        && optional(value, "mimeType", is_text)
        && optional(value, "sizes", is_texts)
        && optional(value, "theme", is_theme)
}

fn is_icons(value: &Json) -> bool {
    is_list_of(value, is_icon)
}

/// Имя и версия программы клиента.
pub fn is_client(value: &Json) -> bool {
    required(value, "name", is_text)
        && required(value, "version", is_text)
        && optional(value, "title", is_text)
        && optional(value, "description", is_text)
        && optional(value, "websiteUrl", is_text)
        && optional(value, "icons", is_icons)
}
