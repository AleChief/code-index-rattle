//! Запись значений в TOML. Вид тот же, что у `toml::to_string`.

use crate::scan::is_key_char;
use ci_json::Json;

/// Вложенность, глубже которой запись отказывает.
const DEPTH: usize = 400;

/// Документ TOML из объекта: сначала простые ключи таблицы, затем вложенные таблицы
/// `[a.b]` и массивы таблиц `[[a.b]]`.
///
/// # Ошибки
///
/// Верхнее значение — не объект, внутри есть `null` или вложенность чрезмерна.
pub fn to_text(value: &Json) -> Result<String, String> {
    let fields = match value {
        Json::Object(fields) => fields,
        _ => {
            // Как и `toml`, сначала сообщаем об ошибке внутри значения.
            push_value(&mut String::new(), value, 0)?;
            return Err("unsupported rust type".to_string());
        }
    };
    let mut writer = Writer {
        out: String::new(),
        is_first: true,
    };
    writer.push_table(fields, "", false, 0)?;
    Ok(writer.out)
}

struct Writer {
    out: String,
    /// Перед первым заголовком пустая строка не нужна.
    is_first: bool,
}

/// Пишется ли значение отдельной таблицей (`true`), а не после `=`.
fn is_table(value: &Json) -> bool {
    match value {
        Json::Object(_) => true,
        Json::Array(items) => {
            for item in items {
                if !matches!(item, Json::Object(_)) {
                    return false;
                }
            }
            !items.is_empty()
        }
        _ => false,
    }
}

impl Writer {
    fn push_header(&mut self, path: &str, open: &str, close: &str) {
        if !self.is_first {
            self.out.push('\n');
        }
        self.is_first = false;
        self.out.push_str(open);
        self.out.push_str(path);
        self.out.push_str(close);
        self.out.push('\n');
    }

    fn push_table(
        &mut self,
        fields: &[(String, Json)],
        path: &str,
        is_item: bool,
        depth: usize,
    ) -> Result<(), String> {
        if depth > DEPTH {
            return Err("recursion limit exceeded".to_string());
        }
        let mut has_values = false;
        for (_, value) in fields {
            has_values = has_values || !is_table(value);
        }
        if is_item {
            self.push_header(path, "[[", "]]");
        } else if path.is_empty() {
            self.is_first = !has_values;
        } else if has_values || fields.is_empty() {
            self.push_header(path, "[", "]");
        }
        for (key, value) in fields {
            if !is_table(value) {
                push_key(&mut self.out, key.as_str());
                self.out.push_str(" = ");
                push_value(&mut self.out, value, depth + 1)?;
                self.out.push('\n');
            }
        }
        for (key, value) in fields {
            if !is_table(value) {
                continue;
            }
            let mut inner = path.to_string();
            if depth > 0 {
                inner.push('.');
            }
            push_key(&mut inner, key.as_str());
            match value {
                Json::Object(children) => {
                    self.push_table(children, inner.as_str(), false, depth + 1)?;
                }
                Json::Array(items) => {
                    for item in items {
                        if let Json::Object(children) = item {
                            self.push_table(children, inner.as_str(), true, depth + 1)?;
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

fn push_value(out: &mut String, value: &Json, depth: usize) -> Result<(), String> {
    if depth > DEPTH {
        return Err("recursion limit exceeded".to_string());
    }
    match value {
        Json::Null => return Err("unsupported unit type".to_string()),
        Json::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Json::Int(number) => out.push_str(number.to_string().as_str()),
        Json::Float(number) => push_float(out, *number),
        Json::String(text) => push_string(out, text.as_str()),
        Json::Array(items) => {
            out.push('[');
            let mut i = 0;
            while i < items.len() {
                if i > 0 {
                    out.push_str(", ");
                }
                push_value(out, &items[i], depth + 1)?;
                i += 1;
            }
            out.push(']');
        }
        Json::Object(fields) => {
            out.push('{');
            let mut i = 0;
            while i < fields.len() {
                out.push_str(if i > 0 { ", " } else { " " });
                push_key(out, fields[i].0.as_str());
                out.push_str(" = ");
                push_value(out, &fields[i].1, depth + 1)?;
                i += 1;
            }
            if i > 0 {
                out.push(' ');
            }
            out.push('}');
        }
    }
    Ok(())
}

fn push_float(out: &mut String, number: f64) {
    if number.is_nan() {
        out.push_str(if number.is_sign_negative() {
            "-nan"
        } else {
            "nan"
        });
        return;
    }
    let text = number.to_string();
    out.push_str(text.as_str());
    if number.is_finite() && !text.contains('.') {
        out.push_str(".0");
    }
}

/// Что есть в строке: от этого зависит, в каких она кавычках.
struct Marks {
    single_quotes: usize,
    double_quotes: usize,
    has_control: bool,
    has_backslash: bool,
    has_newline: bool,
}

fn marks_of(text: &str) -> Marks {
    let mut marks = Marks {
        single_quotes: 0,
        double_quotes: 0,
        has_control: false,
        has_backslash: false,
        has_newline: false,
    };
    let mut singles = 0;
    let mut doubles = 0;
    for byte in text.as_bytes() {
        singles = if *byte == b'\'' { singles + 1 } else { 0 };
        doubles = if *byte == b'"' { doubles + 1 } else { 0 };
        marks.single_quotes = marks.single_quotes.max(singles);
        marks.double_quotes = marks.double_quotes.max(doubles);
        match *byte {
            b'\\' => marks.has_backslash = true,
            b'\t' => {}
            b'\n' => marks.has_newline = true,
            control if control < 0x20 || control == 0x7F => marks.has_control = true,
            _ => {}
        }
    }
    marks
}

pub(crate) fn push_key(out: &mut String, key: &str) {
    let mut is_bare = !key.is_empty();
    for byte in key.as_bytes() {
        is_bare = is_bare && is_key_char(*byte);
    }
    if is_bare {
        out.push_str(key);
        return;
    }
    let marks = marks_of(key);
    let has_control = marks.has_control || marks.has_newline;
    let is_plain = !has_control && !marks.has_backslash && marks.double_quotes == 0;
    if is_plain || has_control || marks.single_quotes > 0 {
        push_basic(out, key, 0);
    } else {
        push_quoted(out, key, "'");
    }
}

/// Строка в самых простых кавычках, при которых не нужны обратные косые.
pub(crate) fn push_string(out: &mut String, text: &str) {
    let marks = marks_of(text);
    let has_escapes = marks.has_control || marks.has_backslash;
    if !has_escapes && marks.double_quotes == 0 && !marks.has_newline {
        push_basic(out, text, 0);
    } else if !marks.has_control && marks.single_quotes == 0 && !marks.has_newline {
        push_quoted(out, text, "'");
    } else if !has_escapes && marks.double_quotes <= 2 {
        push_long_basic(out, text, marks.has_newline);
    } else if !marks.has_control && marks.single_quotes <= 2 {
        out.push_str("'''");
        if marks.has_newline {
            out.push('\n');
        }
        out.push_str(text);
        out.push_str("'''");
    } else if marks.has_newline {
        push_long_basic(out, text, true);
    } else {
        push_basic(out, text, 0);
    }
}

fn push_quoted(out: &mut String, text: &str, quote: &str) {
    out.push_str(quote);
    out.push_str(text);
    out.push_str(quote);
}

fn push_long_basic(out: &mut String, text: &str, has_newline: bool) {
    out.push_str("\"\"");
    if has_newline {
        // Перевод строки сразу после кавычек при чтении отбрасывается.
        out.push_str("\"\n");
        push_escaped(out, text, 2);
        out.push('"');
    } else {
        push_basic(out, text, 2);
    }
    out.push_str("\"\"");
}

fn push_basic(out: &mut String, text: &str, quotes: usize) {
    out.push('"');
    push_escaped(out, text, quotes);
    out.push('"');
}

/// `quotes` — сколько двойных кавычек подряд можно не экранировать: 2 в многострочной
/// строке (там же не экранируется и перевод строки) и 0 в обычной.
fn push_escaped(out: &mut String, text: &str, quotes: usize) {
    let mut run = 0;
    for character in text.chars() {
        run = if character == '"' { run + 1 } else { 0 };
        match character {
            '"' if run > quotes => {
                out.push_str("\\\"");
                run = 0;
            }
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' if quotes == 0 => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push('\n'),
            control if (control as u32) < 0x20 || control as u32 == 0x7F => {
                out.push_str(format!("\\u{:04X}", control as u32).as_str());
            }
            _ => out.push(character),
        }
    }
}
