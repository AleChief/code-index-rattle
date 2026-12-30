//! Ожидания — из тестов `indexer/file_types.rs` и `indexer/hasher.rs`.

use ci_index::kinds::{
    Kind, categorize, is_dual_indexed, is_excluded_dir, parser_for, size_allowed,
};
use ci_index::{clock, decode};
use std::path::Path;

mod common;

fn kind(path: &str) -> Kind {
    categorize(path, &[])
}

#[test]
fn code_and_text() {
    for (path, language) in [
        ("script.py", "python"),
        ("script.PY", "python"),
        ("index.html", "html"),
        ("legacy.htm", "html"),
        ("main.c", "c"),
        ("api.h", "c"),
        ("engine.cpp", "cpp"),
        ("engine.hpp", "cpp"),
        ("Service.cs", "csharp"),
        ("worker.rb", "ruby"),
        ("View.swift", "swift"),
        ("Module.os", "bsl"),
    ] {
        assert_eq!(kind(path), Kind::Code(language), "{path}");
    }
    for path in [
        "readme.md",
        "README.MD",
        "config.toml",
        "data.json",
        "setup.cfg",
        "Main.kt",
        "base/Catalogs/Контрагенты.xml",
        "src/Reports/Отчет/Templates/Схема/Template.dcs",
        "prod.env",
    ] {
        assert_eq!(kind(path), Kind::Text, "{path}");
    }
    for path in [
        "image.png",
        "archive.zip",
        "lib.so",
        "Makefile",
        ".env",
        ".py",
        "dir.py/Makefile",
        "Templates/Печать/Template.mxlx",
        "base/ConfigDumpInfo.xml",
    ] {
        assert_eq!(kind(path), Kind::Binary, "{path}");
    }
}

#[test]
fn dual_indexed_languages() {
    for language in ["html", "php", "c", "cpp", "csharp", "ruby", "swift"] {
        assert!(is_dual_indexed(language), "{language}");
    }
    for language in [
        "python",
        "javascript",
        "typescript",
        "java",
        "rust",
        "go",
        "bsl",
        "xml_1c",
    ] {
        assert!(!is_dual_indexed(language), "{language}");
    }
}

#[test]
fn extra_text_extensions() {
    let extra = [
        "log".to_string(),
        " .conf ".to_string(),
        "TPL".to_string(),
        "py".to_string(),
    ];
    assert_eq!(categorize("app.log", &extra), Kind::Text);
    assert_eq!(categorize("nginx.conf", &extra), Kind::Text);
    assert_eq!(categorize("Page.tpl", &extra), Kind::Text);
    assert_eq!(categorize("image.png", &extra), Kind::Binary);
    assert_eq!(categorize("script.py", &extra), Kind::Code("python"));
}

#[test]
fn parser_choice() {
    let all = ["c".to_string(), "cpp".to_string(), "python".to_string()];
    assert_eq!(parser_for("a/x.h", &all), Some("cpp"));
    assert_eq!(parser_for("x.c", &all), Some("c"));
    assert_eq!(parser_for("x.h", &all[..1]), Some("c"));
    assert_eq!(parser_for("x.rs", &all), None);
    assert_eq!(parser_for("x.htm", &[]), Some("html"));
    assert_eq!(parser_for("Makefile", &all), None);
}

#[test]
fn excluded_dirs() {
    for name in [
        "node_modules",
        ".git",
        "target",
        "__pycache__",
        "obj",
        ".worktrees",
        ".code-index",
    ] {
        assert!(is_excluded_dir(name, &[]), "{name}");
    }
    for name in ["src", "my_project", "bin", "builders", "objects", "Target"] {
        assert!(!is_excluded_dir(name, &[]), "{name}");
    }
    assert!(is_excluded_dir("vendor", &["vendor".to_string()]));
}

#[test]
fn text_size_limit() {
    let allowed = |name: &str, size: u64| size_allowed(Path::new(name), name, size, 1024);
    assert!(allowed("data.json", 1024));
    assert!(!allowed("data.json", 1025));
    assert!(allowed("Configuration.xml", 10 << 20));
    assert!(!allowed("нет/Template.xml", 1025));

    let folder = common::Folder::new();
    let schema = |name: &str, text: &str| {
        folder.write(name, text.as_bytes());
        size_allowed(&folder.root.join(name), name, 11, 10)
    };
    for text in [
        "<DataCompositionSchema xmlns=\"s\">x</DataCompositionSchema>",
        "<?xml version=\"1.0\"?>\n<!-- c -->\n<s:DataCompositionSchema>x</s:DataCompositionSchema>",
    ] {
        assert!(schema("Template.xml", text), "{text}");
        assert!(!schema("Other.xml", text), "{text}");
    }
    for text in [
        "<document xmlns=\"spreadsheet\"><DataCompositionSchema/></document>",
        "<DataCompositionSchemaExtra>x</DataCompositionSchemaExtra>",
        "текст без разметки",
        "",
        "<",
    ] {
        assert!(!schema("Template.xml", text), "{text}");
    }
}

#[test]
fn binary_and_utf16() {
    assert!(decode::is_binary(&[0xFF, 0xFF, 0xFF, 0x7F, 0x00, 0x02]));
    assert!(decode::is_binary(b"prefix\0suffix"));
    assert!(!decode::is_binary("Процедура Тест()".as_bytes()));
    assert!(!decode::is_binary(b""));
    let mut late = vec![b'a'; 8192];
    late.push(0);
    assert!(!decode::is_binary(&late));

    let text = "<?xml version=\"1.0\" encoding=\"UTF-16\"?><Name>Склады</Name>";
    for big_endian in [false, true] {
        let mut bytes = if big_endian {
            vec![0xFE, 0xFF]
        } else {
            vec![0xFF, 0xFE]
        };
        for unit in text.encode_utf16() {
            let pair = if big_endian {
                unit.to_be_bytes()
            } else {
                unit.to_le_bytes()
            };
            bytes.extend_from_slice(&pair);
        }
        assert_eq!(decode::text_of(bytes.clone()).as_deref(), Some(text));
        // Оборванная пара — прежний путь: файл двоичный.
        bytes.push(0x20);
        assert_eq!(decode::text_of(bytes), None);
    }
    assert_eq!(
        decode::text_of(b"broken\x80\xe2\x82".to_vec()).as_deref(),
        Some("broken\u{FFFD}\u{FFFD}")
    );
    assert_eq!(decode::text_of(vec![0xFF]).as_deref(), Some("\u{FFFD}"));
    assert_eq!(decode::text_of(Vec::new()).as_deref(), Some(""));
}

#[test]
fn clock_round_trip() {
    for (seconds, text) in [
        (0, "1970-01-01 00:00:00"),
        (951_782_399, "2000-02-28 23:59:59"),
        (951_868_799, "2000-02-29 23:59:59"),
        (951_868_800, "2000-03-01 00:00:00"),
        (1_798_064_350, "2026-12-23 22:19:10"),
        (4_107_542_399, "2100-02-28 23:59:59"),
        (4_107_542_400, "2100-03-01 00:00:00"),
    ] {
        assert_eq!(clock::format(seconds), text);
        assert_eq!(clock::parse(text), Some(seconds));
    }
    let mut random = common::Random(1);
    for _ in 0..20_000 {
        let seconds = random.below(253_402_300_800) as i64;
        assert_eq!(clock::parse(clock::format(seconds).as_str()), Some(seconds));
    }
    for text in [
        "",
        "2026-12-23",
        "2026-13-01 00:00:00",
        "2026-12-23T22:19:10",
        "２026-12-23 22:19:1",
    ] {
        assert_eq!(clock::parse(text), None, "{text}");
    }
    // Время из испорченного файла ничего не роняет.
    clock::format(i64::MAX);
    clock::format(i64::MIN);
}
