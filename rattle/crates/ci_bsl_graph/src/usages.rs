//! Таблица `metadata_code_usages`: обращения к объектам из модулей и XML.

use crate::code_usages::{Usage, extract_for_index};
use crate::meta_forms::{MetaMaps, owner_ref_from_path};
use crate::xml_usages::extract_xml_usages;
use ci_base::form_bin::{form_module, is_bsl_module, is_form_bin};
use ci_base::index::Index;
use ci_base::info::FileInfo;
use ci_bsl_base::{CodeUsage, Name, Pool};
use ci_bsl_meta::files::{Repo, decode_text};
use ci_bsl_meta::paths;
use std::sync::Arc;

fn add(path: &Name, usages: Vec<Usage>, pool: &mut Pool, out: &mut Vec<CodeUsage>) {
    for usage in usages {
        out.push(CodeUsage {
            object_ref: pool.take(usage.object_ref.as_str()),
            object_ref_key: pool.take(usage.object_ref_key.as_str()),
            member_path: pool.maybe(usage.member_path.as_deref()),
            usage_kind: pool.take(usage.usage_kind),
            file_path: path.clone(),
            line: usage.line,
        });
    }
}

/// Текст модуля сверх предела размера: в индексе его нет, а оригинал разбирает его
/// вместе с остальными. `None` — текст есть в индексе или файл пропал с диска.
pub fn text_beyond_limit(index: &Index, file: &FileInfo) -> Option<String> {
    if !file.oversize || file.text_len > 0 {
        return None;
    }
    let bytes = std::fs::read(paths::join(index.root.as_str(), file.path.as_str())).ok()?;
    if is_form_bin(file.path.as_str()) {
        return form_module(&bytes);
    }
    // Как в индексе: UTF-16 — по метке, в остальном метка порядка байтов остаётся в тексте.
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        if let Ok(text) = decode_text(&bytes) {
            return Some(text);
        }
    }
    Some(String::from_utf8_lossy(&bytes).to_string())
}

/// Обращения из модуля BSL; у остальных файлов их здесь нет.
pub fn usages_of_module(
    index: &Index,
    at: usize,
    maps: &MetaMaps,
    path: &Name,
    pool: &mut Pool,
) -> Vec<CodeUsage> {
    let mut out = Vec::new();
    if !is_bsl_module(path) {
        return out;
    }
    let owner = owner_ref_from_path(path.as_str());
    let big = text_beyond_limit(index, &index.files[at]);
    let known = index.text(at);
    let content = match &big {
        Some(text) => text.as_str(),
        None => known.as_str(),
    };
    let usages = extract_for_index(maps, content, owner.as_deref());
    add(path, usages, pool, &mut out);
    out
}

fn is_xml_source(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".xml")
        && crate::modules::last_segment(path) != "ConfigDumpInfo.xml"
}

/// Текст из индекса, если он полон и без потерь при декодировании.
fn known_text(index: &Index, file: usize) -> Option<Arc<String>> {
    let info = &index.files[file];
    if info.oversize || info.text_len == 0 {
        return None;
    }
    let text = index.text(file);
    if text.contains('\u{fffd}') {
        None
    } else {
        Some(text)
    }
}

/// Обращения из всех XML выгрузки, и из тех, что индекс пропустил по размеру:
/// содержимое, которого в индексе нет, читается с диска, нечитаемое пропускается.
pub fn xml_usages(index: &Index) -> Vec<CodeUsage> {
    let repo = Repo::open(index.root.as_str());
    let mut pool = Pool::default();
    let mut out = Vec::new();
    for path in repo.walk("", false) {
        let path = path.as_str();
        if !is_xml_source(path) {
            continue;
        }
        let known = match index.find(path) {
            Some(file) => known_text(index, file),
            None => None,
        };
        let usages = match known {
            Some(text) => extract_xml_usages(text.as_str()),
            None => match repo.read(path) {
                Ok(text) => extract_xml_usages(text.as_str()),
                Err(_) => continue,
            },
        };
        add(&Name::from(path), usages, &mut pool, &mut out);
    }
    out
}
