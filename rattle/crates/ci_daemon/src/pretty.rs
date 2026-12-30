//! Печать JSON с отступами, как `serde_json::to_string_pretty`.

use ci_json::Json;

/// Глубже отступы не растут: такие ответы строит только сама программа.
const MAX_DEPTH: usize = 64;

pub fn print(value: &Json) -> String {
    let mut out = String::new();
    write(&mut out, value, 0);
    out
}

fn indent(out: &mut String, depth: usize) {
    out.push('\n');
    let mut i = 0;
    while i < depth {
        out.push_str("  ");
        i += 1;
    }
}

fn write(out: &mut String, value: &Json, depth: usize) {
    if depth >= MAX_DEPTH {
        out.push_str(value.to_text().as_str());
        return;
    }
    match value {
        Json::Array(items) if !items.is_empty() => {
            out.push('[');
            let mut i = 0;
            while i < items.len() {
                if i > 0 {
                    out.push(',');
                }
                indent(out, depth + 1);
                write(out, &items[i], depth + 1);
                i += 1;
            }
            indent(out, depth);
            out.push(']');
        }
        Json::Object(fields) if !fields.is_empty() => {
            out.push('{');
            let mut i = 0;
            while i < fields.len() {
                if i > 0 {
                    out.push(',');
                }
                indent(out, depth + 1);
                out.push_str(Json::text(fields[i].0.as_str()).to_text().as_str());
                out.push_str(": ");
                write(out, &fields[i].1, depth + 1);
                i += 1;
            }
            indent(out, depth);
            out.push('}');
        }
        _ => out.push_str(value.to_text().as_str()),
    }
}
