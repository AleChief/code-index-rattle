//! Поведение демона, которое проверяют собственные тесты оригинала (`watcher.rs`,
//! `worker.rs`): правки файлов, которых нет в индексе или которые не читаются.

mod common;

use common::web::{Client, Home, wait};
use std::os::unix::fs::PermissionsExt;

const HEAD: &str = "[daemon]\nhttp_port = 0\n[mcp]\ndedup_enabled = false";
const CONFIGURATION: &str = r#"<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses"><Configuration><Properties><Name>Т</Name></Properties><ChildObjects><CommonModule>Цены</CommonModule><Catalog>Склады</Catalog></ChildObjects></Configuration></MetaDataObject>"#;
const MODULE: &str = r#"<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses"><CommonModule uuid="u-1"><Properties><Name>Цены</Name></Properties></CommonModule></MetaDataObject>"#;
const CODE: &str = "Процедура Р() Экспорт\nКонецПроцедуры\n";

fn versions(version: &str) -> String {
    format!(
        r#"<ConfigDumpInfo><ConfigVersions><Metadata name="CommonModule.Цены" id="u-1" configVersion="{version}"/></ConfigVersions></ConfigDumpInfo>"#
    )
}

/// Описание справочника крупнее предела из `config.json`.
fn catalog(attribute: &str) -> String {
    let padding = "x".repeat(4000);
    format!(
        r#"<MetaDataObject xmlns="http://v8.1c.ru/8.3/MDClasses"><Catalog uuid="u"><Properties><Name>Склады</Name></Properties><ChildObjects><Attribute uuid="a"><Properties><Name>{attribute}</Name></Properties></Attribute></ChildObjects></Catalog></MetaDataObject><!-- {padding} -->"#
    )
}

fn wait_answer(client: &Client, tool: &str, arguments: &str, word: &str) {
    wait(&format!("{tool}: {word}"), || {
        if client.call(tool, arguments).to_text().contains(word) {
            Some(())
        } else {
            None
        }
    });
}

/// Папка 1С под демоном и сервером.
fn start(name: &str) -> (Home, Client) {
    let mut home = Home::new(name);
    let files = [
        (".code-index/config.json", r#"{"max_file_size":3000}"#),
        ("Configuration.xml", CONFIGURATION),
        ("ConfigDumpInfo.xml", &versions("v1")),
        ("Catalogs/Склады.xml", &catalog("Адрес")),
        ("CommonModules/Цены.xml", MODULE),
        ("CommonModules/Цены/Ext/Module.bsl", CODE),
    ];
    home.repo("r", &files);
    home.configure(HEAD, &["r=bsl"]);
    home.start_daemon();
    let port = home.start_serve(&[]);
    (home, Client::connect(port))
}

#[test]
fn an_edit_of_config_dump_info_alone_reaches_the_answers() {
    let (home, client) = start("dump-info");
    let sql = r#"{"repo":"r","sql":"SELECT config_version FROM metadata_modules"}"#;
    wait_answer(&client, "bsl_sql", sql, "v1");
    std::fs::write(format!("{}/r/ConfigDumpInfo.xml", home.dir), versions("v2")).unwrap();
    wait_answer(&client, "bsl_sql", sql, "v2");
}

#[test]
fn an_edit_of_a_description_over_the_size_limit_reaches_the_answers() {
    let (home, client) = start("big-description");
    let object = r#"{"repo":"r","full_name":"Catalog.Склады"}"#;
    wait_answer(&client, "get_object_structure", object, "Адрес");
    let file = format!("{}/r/Catalogs/Склады.xml", home.dir);
    std::fs::write(file, catalog("Телефон")).unwrap();
    wait_answer(&client, "get_object_structure", object, "Телефон");
}

#[test]
fn an_unreadable_edit_makes_the_folder_an_error_until_it_is_read() {
    let mut home = Home::new("unreadable-edit");
    home.repo("r", &[("a.py", "def old():\n    pass\n")]);
    home.configure(HEAD, &["r"]);
    home.start_daemon();
    let file = format!("{}/r/a.py", home.dir);
    // Правка приходит уже закрытой, иначе демон успел бы её прочитать.
    let edited = format!("{}/edited.py", home.dir);
    let mode = |path: &str, bits| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits)).unwrap();
    };
    std::fs::write(&edited, "def changed():\n    pass\n").unwrap();
    mode(&edited, 0);
    if std::fs::read(&edited).is_ok() {
        common::skipped(
            "an_unreadable_edit_makes_the_folder_an_error_until_it_is_read",
            "запущено от root, права файлов не действуют",
        );
        return;
    }
    std::fs::rename(&edited, &file).unwrap();
    wait("папка в ошибке", || {
        let statuses = home.statuses()?;
        if statuses[0].1 == "error" {
            Some(())
        } else {
            None
        }
    });
    let status = |home: &Home| {
        let output = home.run(&["daemon", "status"]);
        String::from_utf8(output.stdout).unwrap()
    };
    let named = "не прочитано файлов 1: a.py";
    assert!(status(&home).contains(named), "{}", status(&home));
    // Удачная правка другого файла папку не открывает.
    std::fs::write(format!("{}/r/b.py", home.dir), "def other():\n    pass\n").unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while std::time::Instant::now() < until {
        assert_ne!(home.statuses().unwrap()[0].1, "ready");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    mode(&file, 0o644);
    home.wait_ready();
    assert!(!status(&home).contains("не прочитано"));
    let port = home.start_serve(&[]);
    let function = r#"{"repo":"r","name":"changed"}"#;
    wait_answer(&Client::connect(port), "get_function", function, "a.py");
}
