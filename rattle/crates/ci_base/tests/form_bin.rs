//! Тесты оригинала `indexer/form_bin.rs`.

use ci_base::form_bin::{form_layout, form_module, is_bsl_module, is_form_bin};

const HEADER: usize = 16;
const BLOCK: usize = 31;
const NONE: usize = 0x7FFF_FFFF;

fn block(size: usize, data: &[u8], block: usize, next: usize) -> Vec<u8> {
    let mut out = format!("\r\n{size:08x} {block:08x} {next:08x} \r\n").into_bytes();
    out.extend_from_slice(data);
    out.resize(BLOCK + block, 0);
    out
}

/// Контейнер той же раскладки, что у Конфигуратора: оглавление, затем заголовок и данные
/// каждого документа. Данные разбиты на два блока.
fn container(documents: &[(&str, &str)]) -> Vec<u8> {
    let mut bytes = vec![0; HEADER];
    bytes[..4].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0x7F]);
    bytes[4..8].copy_from_slice(&512u32.to_le_bytes());
    bytes.extend(block(12 * documents.len(), &[], 512, NONE));
    let mut contents: Vec<u8> = Vec::new();
    for (name, text) in documents {
        let mut header = vec![0u8; 20];
        for unit in name.encode_utf16() {
            header.extend_from_slice(&unit.to_le_bytes());
        }
        header.extend_from_slice(&[0; 4]);
        contents.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        bytes.extend(block(header.len(), &header, header.len(), NONE));
        contents.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        contents.extend_from_slice(&(NONE as u32).to_le_bytes());
        let (first, second) = text.as_bytes().split_at(text.len() / 2);
        let next = bytes.len() + BLOCK + first.len();
        if first.is_empty() {
            bytes.extend(block(text.len(), text.as_bytes(), text.len().max(8), NONE));
        } else {
            bytes.extend(block(text.len(), first, first.len(), next));
            bytes.extend(block(0, second, second.len(), NONE));
        }
    }
    let at = HEADER + BLOCK;
    bytes[at..at + contents.len()].copy_from_slice(&contents);
    bytes
}

#[test]
fn module_is_read_from_the_container() {
    let code = "\u{feff}Процедура ПриОткрытии()\r\n\tОбновить();\r\nКонецПроцедуры\r\n";
    let bytes = container(&[("form", "{27,{18}}"), ("module", code)]);
    assert_eq!(form_module(&bytes).as_deref(), Some(code));
    assert_eq!(form_layout(&bytes).as_deref(), Some("{27,{18}}"));
    // Форма без кода — пустой модуль, а не двоичный файл.
    let empty = container(&[("form", "{27}"), ("module", "")]);
    assert_eq!(form_module(&empty).as_deref(), Some(""));
}

#[test]
fn broken_or_foreign_container_is_refused() {
    assert_eq!(form_module(b"plain text"), None);
    assert_eq!(form_module(&container(&[("form", "{27,{18}}")])), None);
    let bytes = container(&[("form", "{27,{18}}"), ("module", "Процедура А()")]);
    for cut in 0..bytes.len() {
        assert_eq!(form_module(&bytes[..cut]), None, "обрыв на {cut}");
    }
    // Цепочка, указывающая сама на себя, не зацикливает разбор.
    let mut looped = bytes.clone();
    looped[HEADER + 2..HEADER + 10].copy_from_slice(b"00000220");
    looped[HEADER + 20..HEADER + 28].copy_from_slice(b"00000010");
    let _ = form_module(&looped);
}

/// Порча любого байта не роняет разбор.
#[test]
fn any_damage_is_survived() {
    let bytes = container(&[("form", "{27,{18}}"), ("module", "Процедура А()")]);
    for at in 0..bytes.len() {
        for value in [0u8, 0x20, 0x37, 0x46, 0xFF] {
            let mut spoiled = bytes.clone();
            spoiled[at] = value;
            let _ = form_module(&spoiled);
            let _ = form_layout(&spoiled);
        }
    }
}

#[test]
fn only_the_form_content_file_is_recognised() {
    for path in [
        "Catalogs/Т/Forms/Ф/Ext/Form.bin",
        "CommonForms/Ф/Ext/Form.bin",
        "Ext/Form.bin",
    ] {
        assert!(is_form_bin(path) && is_bsl_module(path), "{path}");
    }
    for path in [
        "Catalogs/Т/Ext/ObjectModule.bin",
        "Form.bin",
        "ФормаExt/Form.bin",
        "CommonTemplates/М/Ext/Template.bin",
    ] {
        assert!(!is_form_bin(path) && !is_bsl_module(path), "{path}");
    }
    assert!(is_bsl_module("a/Module.BSL"));
    assert!(!is_bsl_module("a/.bsl"));
}
