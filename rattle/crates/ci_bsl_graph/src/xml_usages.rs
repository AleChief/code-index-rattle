//! Ссылки на картинки и элементы стиля в XML выгрузки.
//!
//! Ищутся подстрокой, построчно: структура XML не нужна. Опись
//! `ConfigDumpInfo.xml` подавать нельзя — в ней перечислены все объекты.

use crate::code_usages::{Usage, make_usage};
use crate::names::is_word;

pub fn extract_xml_usages(content: &str) -> Vec<Usage> {
    let mut out = Vec::new();
    let mut number = 0;
    for line in content.split('\n') {
        number += 1;
        scan_marker(
            line,
            "CommonPicture.",
            "CommonPicture",
            "common_picture",
            number,
            &mut out,
        );
        scan_marker(line, "style:", "StyleItem", "style_item", number, &mut out);
    }
    out
}

fn scan_marker(
    line: &str,
    marker: &str,
    canonical: &str,
    kind: &'static str,
    number: usize,
    out: &mut Vec<Usage>,
) {
    let mut rest = line;
    while let Some(at) = rest.find(marker) {
        rest = &rest[at + marker.len()..];
        let mut name = String::new();
        for c in rest.chars() {
            if !is_word(c) {
                break;
            }
            name.push(c);
        }
        if !name.is_empty() {
            out.push(make_usage(canonical, name.as_str(), None, kind, number));
        }
    }
}
