//! Когда папка считается выгрузкой 1С. Первые пять случаев — из `processor.rs` оригинала.

use ci_bsl::{applies, is_configuration};
use common::Folder;

mod common;

fn detects(files: &[&str]) -> bool {
    let folder = Folder::new();
    for name in files {
        folder.write(name, b"");
    }
    is_configuration(&folder.index())
}

#[test]
fn configuration_xml_in_the_root() {
    assert!(!detects(&[]));
    assert!(detects(&["Configuration.xml"]));
}

#[test]
fn several_configurations() {
    assert!(detects(&["base/Configuration.xml"]));
    assert!(detects(&[
        "base/Configuration.xml",
        "extensions/EF_X/Configuration.xml"
    ]));
    assert!(detects(&["extensions/EF_X/Configuration.xml"]));
}

#[test]
fn edt_project() {
    assert!(detects(&["src/Configuration/Configuration.mdo"]));
    assert!(detects(&["проект/src/Configuration/Configuration.mdo"]));
}

#[test]
fn deep_marker_does_not_count() {
    assert!(!detects(&["a/b/c/Configuration.xml"]));
}

#[test]
fn similar_files_do_not_count() {
    assert!(!detects(&[
        "base/configuration.xml",
        "Configuration.mdo",
        "Module.bsl"
    ]));
    // Служебные папки не просматриваются.
    assert!(!detects(&[
        "node_modules/base/Configuration.xml",
        ".git/Configuration.xml"
    ]));
}

#[test]
fn excluded_folders_do_not_count() {
    let folder = Folder::new();
    folder.write("старое/Configuration.xml", b"");
    assert!(is_configuration(&folder.index()));
    folder.write(
        ".code-index/config.json",
        "{\"exclude_dirs\":[\"старое\"]}".as_bytes(),
    );
    assert!(!is_configuration(&folder.index()));
}

/// Папка или ссылка с таким именем — не выгрузка; в корне оригинал по ссылке ходит.
#[test]
fn marker_must_be_a_file() {
    let folder = Folder::new();
    folder.write("base/Configuration.xml/a", b"");
    folder.write("other/real.xml", b"");
    std::os::unix::fs::symlink("real.xml", folder.root.join("other/Configuration.xml")).unwrap();
    assert!(!is_configuration(&folder.index()));
    std::os::unix::fs::symlink("other/real.xml", folder.root.join("Configuration.xml")).unwrap();
    assert!(is_configuration(&folder.index()));
}

#[test]
fn language_decides_for_a_mixed_repository() {
    let folder = Folder::new();
    folder.write("base/Configuration.xml", b"");
    folder.write("Cargo.toml", b"");
    let index = folder.index();
    let found = ci_index::detect_language(&index.root);
    assert_eq!(found, Some("rust"));
    assert!(!applies(&index, found));
    assert!(applies(&index, Some("bsl")));
    assert!(applies(&index, None));
    // Обработки без конфигурации: язык bsl задан или найден по большинству файлов.
    let folder = Folder::new();
    folder.write("a.bsl", b"");
    let index = folder.index();
    assert!(applies(&index, ci_index::detect_language(&index.root)));
    assert!(!applies(&index, None));
}
