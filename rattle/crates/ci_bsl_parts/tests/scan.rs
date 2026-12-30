//! Обход выгрузки, имена по путям и чтение файлов. Ожидания — из тестов
//! `index_extras/scan.rs`, `index_extras/tests.rs` и `xml/mod.rs`.

use ci_bsl_meta::files::{Repo as Disk, decode_text};
use ci_bsl_parts::forms::decode_form_path;
use ci_bsl_parts::nfc::nfc;
use ci_bsl_parts::paths::subsystem_full_name;
use ci_bsl_parts::scan::Scan;
use ci_bsl_parts::split_template_name;
use common::Repo;

mod common;

#[test]
fn file_kinds() {
    let mut repo = Repo::new();
    for path in [
        "Configuration.xml",
        "ConfigDumpInfo.xml",
        "Catalogs/Товары.xml",
        "Catalogs/Товары/Forms/Форма/Ext/Form.xml",
        "Catalogs/Товары/Forms/Форма.xml",
        "Catalogs/Товары/Templates/Печать.xml",
        "Catalogs/Товары/Templates/Печать/Ext/Template.dcs",
        "Catalogs/Товары/Ext/Predefined.xml",
        "Subsystems/Продажи/Subsystems/Опт.xml",
        "EventSubscriptions/Подписка.xml",
        "Roles/Админ/Ext/Rights.xml",
        "DefinedTypes/Тип.xml",
        "FunctionalOptions/Опция.xml",
        "ExchangePlans/Обмен/Ext/Content.xml",
        "CommonModules/Общий/Ext/Module.bsl",
    ] {
        repo.write(&format!("base/{path}"), "<x/>");
    }
    let scan = Scan::build(&Disk::open(&repo.root));
    assert_eq!(scan.areas, [repo.path("base")]);
    assert_eq!(scan.subsystems.len(), 1);
    assert_eq!(scan.forms.len(), 1);
    assert_eq!(scan.templates.len(), 1);
    assert_eq!(scan.event_subscriptions.len(), 1);
    assert_eq!(scan.rights.len(), 1);
    assert_eq!(scan.defined_types.len(), 1);
    assert_eq!(scan.functional_options.len(), 1);
    assert_eq!(scan.exchange_content.len(), 1);
    assert!(scan.edt_sources().is_empty());
}

#[test]
fn base_goes_before_extensions() {
    let mut repo = Repo::new();
    for area in ["extensions/EF_A", "base", "a", "CFE/Б"] {
        repo.write(&format!("{area}/Configuration.xml"), "<x/>");
    }
    let scan = Scan::build(&Disk::open(&repo.root));
    let want = [
        repo.path("base"),
        repo.path("a"),
        repo.path("CFE/Б"),
        repo.path("extensions/EF_A"),
    ];
    assert_eq!(scan.areas, want);
}

/// Маркер EDT ищется до четырёх сегментов, но если он есть, берутся все.
#[test]
fn edt_sources() {
    let marker = "Configuration/Configuration.mdo";
    let mut repo = Repo::new();
    repo.write(&format!("a/b/c/{marker}"), "<x/>");
    assert!(
        Scan::build(&Disk::open(&repo.root))
            .edt_sources()
            .is_empty()
    );
    repo.write(&format!("z/src/{marker}"), "<x/>");
    repo.write(&format!("Extensions/src/{marker}"), "<x/>");
    let sources = Scan::build(&Disk::open(&repo.root)).edt_sources();
    assert_eq!(
        sources,
        [
            repo.path("z/src"),
            repo.path("a/b/c"),
            repo.path("Extensions/src")
        ]
    );
}

#[test]
fn excluded_folders() {
    let mut repo = Repo::new();
    for path in [
        "node_modules/a.xml",
        "src/build/b.xml",
        "src/свой/c.xml",
        "src/d.xml",
    ] {
        repo.write(path, "");
    }
    let names = |repo: &Repo| Disk::open(&repo.root).walk("", false);
    assert_eq!(names(&repo), ["src/d.xml", "src/свой/c.xml"]);
    repo.write(
        ".code-index/config.json",
        "\u{feff}{\"exclude_dirs\":[\"свой\"]}",
    );
    assert_eq!(names(&repo), ["src/d.xml"]);
    // Настройки с полем не того типа оригинал не читает вовсе.
    for (field, is_read) in [
        ("\"max_files\":\"1\"", false),
        ("\"max_files\":-1", false),
        ("\"max_files\":1", true),
        ("\"grep_code_trigram\":1", false),
        ("\"defer_fts\":null", false),
        ("\"defer_fts\":true", true),
        ("\"storage_mode\":1", false),
        ("\"memory_max_percent\":256", false),
        ("\"memory_max_percent\":255", true),
        ("\"memory_estimate_factor\":\"2\"", false),
        ("\"repo_language\":1", false),
        ("\"repo_language\":null", true),
        ("\"languages\":[1]", false),
    ] {
        let text = format!("{{\"exclude_dirs\":[\"свой\"],{field}}}");
        repo.write(".code-index/config.json", text.as_str());
        assert_eq!(names(&repo).len(), if is_read { 1 } else { 2 }, "{field}");
    }
}

#[test]
fn subsystem_names() {
    let name = |path: &str| subsystem_full_name("/r/Subsystems", &format!("/r/Subsystems/{path}"));
    for (path, want) in [
        ("A.xml", "Subsystem.A"),
        ("A/Subsystems/B.xml", "Subsystem.A.Subsystem.B"),
        (
            "A/Subsystems/B/Subsystems/C.xml",
            "Subsystem.A.Subsystem.B.Subsystem.C",
        ),
        ("A/A.mdo", "Subsystem.A"),
        ("A/Subsystems/B/B.mdo", "Subsystem.A.Subsystem.B"),
    ] {
        assert_eq!(name(path).as_deref(), Some(want));
    }
    for path in [
        "A/Ext/CommandInterface.xml",
        "A/Forms/B.xml",
        "A/Subsystems/B/C.mdo",
        "A/Subsystems",
    ] {
        assert_eq!(name(path), None, "{path}");
    }
    assert_eq!(
        subsystem_full_name("/r/Subsystems", "/r/Catalogs/A.xml"),
        None
    );
}

#[test]
fn form_paths() {
    let repo = Repo::new();
    let scan = Scan::build(&Disk::open(&repo.root));
    let owner = |path: &str| decode_form_path(&scan, &repo.path(path));
    let want = |owner: &str, name: &str| Some((owner.to_string(), name.to_string()));
    assert_eq!(
        owner("CommonForms/ВыборПериода/Ext/Form.xml"),
        want("CommonForms.ВыборПериода", "ВыборПериода")
    );
    assert_eq!(
        owner("Documents/Реализация/Forms/ФормаДокумента/Ext/Form.xml"),
        want("Documents.Реализация", "ФормаДокумента")
    );
    assert_eq!(
        owner("Catalogs/Товары/Forms/Список/Ext/Form.bin"),
        want("Catalogs.Товары", "Список")
    );
    assert_eq!(owner("Form.xml"), None);
}

#[test]
fn template_names() {
    let split = |name: &str| split_template_name(name);
    let want = |owner: &str, name: &str| (owner.to_string(), name.to_string());
    assert_eq!(split("Report.X.Template.Y"), want("Report.X", "Y"));
    assert_eq!(split("CommonTemplate.Y"), want("CommonTemplate.Y", "Y"));
}

#[test]
fn encodings() {
    let text = "<?xml version=\"1.0\"?><a>Товары ё</a>";
    let decode = |bytes: &[u8]| decode_text(bytes);
    let mut little: Vec<u8> = vec![0xFF, 0xFE];
    let mut big: Vec<u8> = vec![0xFE, 0xFF];
    for unit in text.encode_utf16() {
        little.extend_from_slice(&unit.to_le_bytes());
        big.extend_from_slice(&unit.to_be_bytes());
    }
    let mut marked: Vec<u8> = vec![0xEF, 0xBB, 0xBF];
    marked.extend_from_slice(text.as_bytes());
    for bytes in [text.as_bytes(), &marked, &little, &big] {
        assert_eq!(decode(bytes).as_deref(), Ok(text));
    }
    // Оборванная пара байтов и чужая кодировка — ошибка, а не пустой текст.
    little.pop();
    assert!(decode(&little).unwrap_err().contains("UTF-16LE"));
    assert!(decode(&[0xC0, 0x80]).is_err());
}

#[test]
fn normal_form() {
    for (text, want) in [
        ("Тестовыи\u{306}", "Тестовый"),
        ("е\u{308}", "ё"),
        ("\u{212A}", "K"),
        ("\u{1112}\u{1161}\u{11AB}", "\u{D55C}"),
        ("a\u{315}\u{300}", "\u{E0}\u{315}"),
        ("Йод ёж", "Йод ёж"),
    ] {
        assert_eq!(nfc(text), want);
    }
}

/// Длинный ряд сочетаемых знаков из испорченного файла расставляется без квадратичного
/// перебора: файл в 600 КБ вешал построение индекса.
#[test]
fn long_run_of_marks_is_ordered_at_once() {
    let half = 100_000;
    let text = format!(
        "А{}{}Б",
        "\u{327}\u{301}".repeat(half),
        "\u{323}".repeat(half)
    );
    let want = format!(
        "А{}{}{}Б",
        "\u{327}".repeat(half),
        "\u{323}".repeat(half),
        "\u{301}".repeat(half)
    );
    let start = std::time::Instant::now();
    assert!(nfc(&text) == want);
    assert!(start.elapsed().as_secs() < 5);
}
